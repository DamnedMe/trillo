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
/// How often the server is asked while Trillo runs (also beside the clock,
/// where it can stay for days): one small request, so a release shows up
/// within minutes and not hours.
const EVERY: Duration = Duration::from_secs(15 * 60);
/// After a failed check (no network, server busy), sooner.
const RETRY: Duration = Duration::from_secs(5 * 60);
/// A window brought back from the clock checks again, at most this often.
const SOON: Duration = Duration::from_secs(2 * 60);
/// The thread looks at the wall clock this often, so that time spent
/// asleep (a laptop's lid closed) counts: a monotonic wait would not.
const TICK: Duration = Duration::from_secs(60);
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

/// Why the update thread was woken before its time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wake {
    /// "Verifica aggiornamenti": always checks.
    Now,
    /// The window came back: checks unless it did a moment ago.
    Soon,
}

static WAKE: std::sync::Mutex<Option<std::sync::mpsc::Sender<Wake>>> = std::sync::Mutex::new(None);

fn wake(why: Wake) {
    if let Some(tx) = WAKE.lock().ok().and_then(|w| w.clone()) {
        let _ = tx.send(why);
    }
}

/// Asks the update thread to check right away ("Verifica aggiornamenti").
pub fn check_now() {
    wake(Wake::Now);
}

/// Asks for a check unless one ran in the last couple of minutes (the
/// window was brought back from the clock).
pub fn check_soon() {
    wake(Wake::Soon);
}

/// Whether a check is due: `since` is the wall-clock time since the last
/// one (`None` when the clock went backwards, which counts as due).
fn due(why: Option<Wake>, since: Option<Duration>, failed: bool) -> bool {
    let Some(since) = since else { return true };
    match why {
        Some(Wake::Now) => true,
        Some(Wake::Soon) => since >= SOON,
        None => since >= if failed { RETRY } else { EVERY },
    }
}

fn clock() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

/// Checks for releases in the background: soon after start, then every
/// quarter of an hour (by the wall clock, so sleep counts), sooner after a
/// failure, or at once when [`check_now`] asks. `report` runs (on that
/// thread) each time the status changes; a downloaded release is
/// [`Status::Ready`]. With a release already downloaded it keeps asking,
/// so an even newer one replaces it.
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
    let (tx, rx) = std::sync::mpsc::channel::<Wake>();
    if let Ok(mut wake) = WAKE.lock() {
        *wake = Some(tx);
    }
    let spawned = std::thread::Builder::new()
        .name("trillo-update".into())
        .spawn(move || {
            use std::sync::mpsc::RecvTimeoutError;
            use std::time::SystemTime;
            // The first check: shortly after start, whatever wakes it.
            if let Err(RecvTimeoutError::Disconnected) = rx.recv_timeout(FIRST_CHECK) {
                return;
            }
            let mut ready: Option<Ready> = None;
            let mut why = Some(Wake::Now);
            let mut last = SystemTime::UNIX_EPOCH;
            let mut failed = false;
            loop {
                if due(why, SystemTime::now().duration_since(last).ok(), failed) {
                    last = SystemTime::now();
                    // A downloaded release stays shown while it checks.
                    if ready.is_none() {
                        report(Status::Checking);
                    }
                    match check(&api, &key, platform, &report) {
                        Ok(Some(r)) => {
                            failed = false;
                            ready = Some(r.clone());
                            report(Status::Ready(r));
                        }
                        Ok(None) => {
                            failed = false;
                            match &ready {
                                Some(r) => report(Status::Ready(r.clone())),
                                None => report(Status::UpToDate(clock())),
                            }
                        }
                        Err(e) => {
                            failed = true;
                            tracing::info!("aggiornamenti: {e}");
                            match &ready {
                                Some(r) => report(Status::Ready(r.clone())),
                                None => report(Status::Failed(clock(), e)),
                            }
                        }
                    }
                }
                why = match rx.recv_timeout(TICK) {
                    Ok(w) => Some(w),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                };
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

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: Duration = Duration::from_secs(60);

    #[test]
    fn regular_checks_every_quarter_hour() {
        assert!(!due(None, Some(14 * MIN), false));
        assert!(due(None, Some(15 * MIN), false));
        // A night asleep counts as time passed.
        assert!(due(None, Some(8 * 60 * MIN), false));
    }

    #[test]
    fn retries_sooner_after_failure() {
        assert!(!due(None, Some(4 * MIN), true));
        assert!(due(None, Some(5 * MIN), true));
    }

    #[test]
    fn button_always_checks_window_not_twice_in_a_row() {
        assert!(due(Some(Wake::Now), Some(Duration::ZERO), false));
        assert!(!due(Some(Wake::Soon), Some(MIN), false));
        assert!(due(Some(Wake::Soon), Some(3 * MIN), false));
    }

    #[test]
    fn clock_going_backwards_checks() {
        assert!(due(None, None, false));
    }
}
