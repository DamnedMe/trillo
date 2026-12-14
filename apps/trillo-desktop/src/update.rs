//! Automatic updates (ADR 010). A thread asks the team's server for the
//! latest release, checks CI's signature with the key built into the app,
//! downloads the installer for this system and checks its SHA-256. Then the
//! header shows "Aggiorna a X": a click (or the next start) hands over to
//! the installer, which replaces the app and starts it again.
//!
//! Only copies installed by trillo-setup update themselves: a copy started
//! from an archive has no installer next to it and is left alone.

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use trillo_core::api::Api;
use trillo_update::{Signed, is_newer, parse_public_key, sha256_hex, this_platform, verify};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const FIRST_CHECK: Duration = Duration::from_secs(30);
const EVERY: Duration = Duration::from_secs(6 * 3600);
/// After this many failed attempts at start, wait for a click instead.
const MAX_ATTEMPTS: u32 = 2;

/// A downloaded release, ready to install.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ready {
    pub version: String,
    #[serde(default)]
    pub notes: String,
    pub installer: PathBuf,
    #[serde(default)]
    pub attempts: u32,
}

/// CI's public key, built in from `TRILLO_UPDATE_PUBKEY` (none in builds
/// made without the secret: then nothing is checked).
fn public_key() -> Option<ed25519_dalek::VerifyingKey> {
    option_env!("TRILLO_UPDATE_PUBKEY").and_then(|k| parse_public_key(k).ok())
}

/// Whether this copy was installed by trillo-setup (its uninstaller sits
/// next to the app).
fn installed() -> bool {
    let setup = if cfg!(windows) {
        "trillo-setup.exe"
    } else {
        "trillo-setup"
    };
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join(setup)))
        .is_some_and(|p| p.exists())
}

fn folder() -> PathBuf {
    crate::settings::data_dir().join("aggiornamenti")
}

fn ready_file() -> PathBuf {
    folder().join("pronto.json")
}

/// A downloaded release newer than this app. Cleans up the folder once
/// the update is installed (or no longer useful).
pub fn pending() -> Option<Ready> {
    let text = std::fs::read_to_string(ready_file()).ok()?;
    match serde_json::from_str::<Ready>(&text) {
        Ok(r) if is_newer(&r.version, CURRENT) && r.installer.exists() => Some(r),
        _ => {
            let _ = std::fs::remove_dir_all(folder());
            None
        }
    }
}

/// Right after an update: the new version and its notes, once.
pub fn just_installed() -> Option<Ready> {
    let text = std::fs::read_to_string(ready_file()).ok()?;
    let ready: Ready = serde_json::from_str(&text).ok()?;
    (ready.version == CURRENT).then_some(ready)
}

/// At start: installs a downloaded release right away, unless it already
/// failed twice. Returns true when the installer took over and the app
/// should exit. `minimized`: the app was started with the computer.
pub fn apply_at_start(minimized: bool) -> bool {
    match pending() {
        Some(r) if r.attempts < MAX_ATTEMPTS => apply(&r, minimized).is_ok(),
        _ => false,
    }
}

/// Starts the installer in update mode; the caller then quits so the
/// installer can replace the app and start it again.
pub fn apply(ready: &Ready, minimized: bool) -> std::io::Result<()> {
    let mut counted = ready.clone();
    counted.attempts += 1;
    if let Ok(text) = serde_json::to_string(&counted) {
        let _ = std::fs::write(ready_file(), text);
    }
    let mut installer = std::process::Command::new(&ready.installer);
    installer.args(["--update", "--wait", &std::process::id().to_string()]);
    if minimized {
        installer.arg("--minimized");
    }
    installer.spawn().map(|_| ())
}

/// Where automatic updates stand, for the settings page.
#[derive(Debug, Clone)]
pub enum Status {
    /// This copy does not update itself (the reason, in words).
    Off(String),
    Checking,
    /// Checked at this time (`HH:MM`): nothing newer.
    UpToDate(String),
    Downloading(String),
    Ready(Ready),
    /// The last check failed (time and why).
    Failed(String, String),
}

static WAKE: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>> = std::sync::Mutex::new(None);

/// Asks the update thread to check right away ("Verifica aggiornamenti").
pub fn check_now() {
    if let Some(tx) = WAKE.lock().ok().and_then(|w| w.clone()) {
        let _ = tx.send(());
    }
}

fn clock() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

/// Checks for releases in the background: soon after start, then every six
/// hours, or at once when [`check_now`] asks. `report` runs (on that
/// thread) each time the status changes; a downloaded release is
/// [`Status::Ready`].
pub fn start(api: Api, report: impl Fn(Status) + Send + 'static) {
    let (Some(key), Some(platform)) = (public_key(), this_platform()) else {
        report(Status::Off(
            "Questa versione di prova non si aggiorna da sola.".into(),
        ));
        return;
    };
    if !installed() {
        tracing::info!("aggiornamenti automatici spenti: copia non installata");
        report(Status::Off(
            "Questa copia è stata avviata senza installarla, quindi non si aggiorna da sola."
                .into(),
        ));
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    if let Ok(mut wake) = WAKE.lock() {
        *wake = Some(tx);
    }
    let spawned = std::thread::Builder::new()
        .name("trillo-update".into())
        .spawn(move || {
            let mut wait = FIRST_CHECK;
            let mut ready: Option<Ready> = None;
            loop {
                // A click on "Verifica aggiornamenti" ends the wait early.
                if let Err(std::sync::mpsc::RecvTimeoutError::Disconnected) = rx.recv_timeout(wait)
                {
                    return;
                }
                wait = EVERY;
                if let Some(r) = &ready {
                    report(Status::Ready(r.clone()));
                    continue;
                }
                report(Status::Checking);
                match check(&api, &key, platform, &report) {
                    Ok(Some(r)) => {
                        ready = Some(r.clone());
                        report(Status::Ready(r));
                    }
                    Ok(None) => report(Status::UpToDate(clock())),
                    Err(e) => {
                        tracing::info!("aggiornamenti: {e}");
                        report(Status::Failed(clock(), e));
                    }
                }
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("aggiornamenti: {e}");
    }
}

fn check(
    api: &Api,
    key: &ed25519_dalek::VerifyingKey,
    platform: &str,
    report: &dyn Fn(Status),
) -> Result<Option<Ready>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(900)))
        .build()
        .into();
    let token = api.token().ok_or("non registrato")?;
    let get = |path: &str| {
        agent
            .get(format!("{}{path}", api.base()))
            .header("authorization", format!("Bearer {token}"))
            .call()
            .map_err(|e| e.to_string())
    };

    let mut res = get(trillo_update::UPDATES_PATH)?;
    match res.status().as_u16() {
        200 => {}
        404 | 503 => return Ok(None),
        s => return Err(format!("il server ha risposto {s}")),
    }
    let signed: Signed = res.body_mut().read_json().map_err(|e| e.to_string())?;
    let manifest = verify(&signed, key).map_err(|e| e.to_string())?;
    if !is_newer(&manifest.version, CURRENT) {
        return Ok(None);
    }
    let Some(file) = manifest.file_for(platform) else {
        return Ok(None);
    };
    if let Some(r) = pending().filter(|r| r.version == manifest.version) {
        return Ok(Some(r));
    }

    tracing::info!("scarico Trillo {}", manifest.version);
    report(Status::Downloading(manifest.version.clone()));
    let mut res = get(&format!(
        "{}/{}",
        trillo_update::UPDATE_FILES_PATH,
        file.sha256
    ))?;
    if res.status().as_u16() != 200 {
        return Err(format!("installer non scaricato ({})", res.status()));
    }
    let bytes = res
        .body_mut()
        .with_config()
        .limit(file.size + 1)
        .read_to_vec()
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 != file.size || sha256_hex(&bytes) != file.sha256 {
        return Err("installer scaricato ma diverso da quello firmato".into());
    }

    let _ = std::fs::remove_dir_all(folder());
    std::fs::create_dir_all(folder()).map_err(|e| e.to_string())?;
    let name = if cfg!(windows) {
        format!("Trillo-Setup-{}.exe", manifest.version)
    } else {
        format!("Trillo-Setup-{}", manifest.version)
    };
    let installer = folder().join(name);
    std::fs::write(&installer, &bytes).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&installer, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    let ready = Ready {
        version: manifest.version,
        notes: manifest.notes,
        installer,
        attempts: 0,
    };
    let text = serde_json::to_string(&ready).map_err(|e| e.to_string())?;
    std::fs::write(ready_file(), text).map_err(|e| e.to_string())?;
    Ok(Some(ready))
}
