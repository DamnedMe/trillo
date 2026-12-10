//! What installing and removing Trillo does, the same on every system; the
//! system-specific parts (shortcuts, autostart, uninstall entry) are in
//! `windows.rs` and `linux.rs`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

#[cfg(target_os = "linux")]
use crate::linux as os;
use crate::payload;
#[cfg(windows)]
use crate::windows as os;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The choices of the "Come lo vuoi?" step.
#[derive(Debug, Clone)]
pub struct Options {
    pub dir: PathBuf,
    pub autostart: bool,
    pub shortcut: bool,
}

/// A Trillo already on this computer.
#[derive(Debug, Clone)]
pub struct Installed {
    pub dir: PathBuf,
    pub version: String,
}

/// The lines under the progress bar.
pub fn install_tasks() -> Vec<&'static str> {
    vec![
        "Estraggo i file",
        "Controllo che siano integri",
        "Copio i file",
        if cfg!(windows) {
            "Creo le scorciatoie"
        } else {
            "Registro l'app nel menu"
        },
    ]
}

pub fn uninstall_tasks(remove_data: bool) -> Vec<&'static str> {
    let mut t = vec![
        "Chiudo Trillo",
        "Tolgo scorciatoie e avvio automatico",
        "Tolgo i file",
    ];
    if remove_data {
        t.push("Cancello chat e impostazioni");
    }
    t
}

pub fn default_dir() -> PathBuf {
    os::default_dir()
}

pub fn installed() -> Option<Installed> {
    os::installed()
}

/// The choices made at install time, kept when updating.
pub fn current_options(dir: PathBuf) -> Options {
    let (autostart, shortcut) = os::current_choices();
    Options {
        dir,
        autostart,
        shortcut,
    }
}

/// Waits (up to 20 seconds) for the app that started the update to close.
pub fn wait_for(pid: u32) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while os::is_running(pid) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// The app inside `dir`.
pub fn app_path(dir: &Path) -> PathBuf {
    dir.join(if cfg!(windows) {
        "trillo.exe"
    } else {
        "trillo"
    })
}

/// Where the uninstaller (a copy of this program) lives.
pub fn setup_path(dir: &Path) -> PathBuf {
    dir.join(if cfg!(windows) {
        "trillo-setup.exe"
    } else {
        "trillo-setup"
    })
}

/// Installs (or updates) Trillo. `progress` gets the task number and the
/// whole job's progress, 0 to 1. Returns the installed app.
pub fn install(opts: &Options, progress: &dyn Fn(usize, f32)) -> Result<PathBuf> {
    if !payload::present() {
        bail!(
            "questo installer è una versione di prova senza Trillo dentro: scarica quello completo dalla CI"
        );
    }
    progress(0, 0.0);
    let app = payload::unpack(&|f| progress(0, f * 0.4)).context("file non estratti")?;
    progress(1, 0.42);
    if !payload::intact(&app) {
        bail!("i file dell'installer sono rovinati: scaricalo di nuovo");
    }
    progress(2, 0.55);
    std::fs::create_dir_all(&opts.dir)
        .with_context(|| format!("non riesco a creare {}", opts.dir.display()))?;
    os::close_running();
    let target = app_path(&opts.dir);
    replace_file(&target, &app)
        .with_context(|| format!("non riesco a scrivere {}", target.display()))?;
    progress(2, 0.7);
    // The uninstaller: a copy of this program next to the app.
    let me = std::env::current_exe().context("installer non trovato")?;
    let setup = setup_path(&opts.dir);
    if !same_file(&me, &setup) {
        let bytes = std::fs::read(&me).context("installer non leggibile")?;
        replace_file(&setup, &bytes).context("programma di disinstallazione non copiato")?;
    }
    progress(3, 0.85);
    os::register(opts, &target, &setup).context("scorciatoie non create")?;
    progress(3, 1.0);
    Ok(target)
}

/// Removes Trillo; with `remove_data` also the chats and the settings.
pub fn uninstall(remove_data: bool, progress: &dyn Fn(usize, f32)) -> Result<()> {
    let steps = if remove_data { 4.0 } else { 3.0 };
    progress(0, 0.0);
    os::close_running();
    progress(1, 1.0 / steps);
    let dir = installed().map(|i| i.dir).unwrap_or_else(default_dir);
    os::unregister(&dir).context("scorciatoie non tolte")?;
    progress(2, 2.0 / steps);
    os::remove_files(&dir).context("file non tolti")?;
    if remove_data {
        progress(3, 3.0 / steps);
        for d in os::data_dirs() {
            if d.exists() {
                std::fs::remove_dir_all(&d)
                    .with_context(|| format!("non riesco a cancellare {}", d.display()))?;
            }
        }
    }
    progress(steps as usize - 1, 1.0);
    Ok(())
}

/// What the installer put in `dir`: the app, the uninstaller, the version
/// file and copies left by updates. Uninstalling removes only these, so a
/// folder the person chose keeps anything else they put there.
pub fn our_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_lowercase();
            e.path().is_file() && (name.starts_with("trillo") || name == "versione")
        })
        .map(|e| e.path())
        .collect()
}

/// Starts the installed app and returns at once; `minimized` as it was
/// when an update began in the background.
pub fn launch(app: &Path, minimized: bool) -> Result<()> {
    std::process::Command::new(app)
        .args(minimized.then_some("--minimized"))
        .current_dir(app.parent().unwrap_or(Path::new(".")))
        .spawn()
        .with_context(|| format!("non riesco ad avviare {}", app.display()))?;
    Ok(())
}

/// Writes `bytes` to `path` without breaking a copy that is running: the new
/// file is written next to it and then takes its place (on Windows the
/// running one is first moved aside, which Windows allows).
fn replace_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let fresh = path.with_extension("nuovo");
    std::fs::write(&fresh, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fresh, std::fs::Permissions::from_mode(0o755))?;
    }
    if cfg!(windows) && path.exists() {
        let old = path.with_extension(format!(
            "vecchio-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
        ));
        std::fs::rename(path, &old)?;
        // Gone now if nothing runs it, otherwise at the next update.
        let _ = std::fs::remove_file(&old);
    }
    std::fs::rename(&fresh, path)?;
    clean_leftovers(path);
    Ok(())
}

/// Old copies moved aside by earlier updates.
fn clean_leftovers(path: &Path) {
    let (Some(dir), Some(stem)) = (path.parent(), path.file_stem()) else {
        return;
    };
    let prefix = format!("{}.vecchio-", stem.to_string_lossy());
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().starts_with(&prefix) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// "Circa 25 MB di spazio".
pub fn size_label(bytes: u64) -> String {
    let mb = (bytes as f64 / (1024.0 * 1024.0)).ceil().max(1.0) as u64;
    format!("Circa {mb} MB di spazio")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_keeps_one_copy() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("trillo");
        replace_file(&p, b"uno").unwrap();
        replace_file(&p, b"due").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"due");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn uninstalling_leaves_other_files() {
        let dir = tempfile::tempdir().unwrap();
        for f in [
            "trillo",
            "trillo-setup",
            "VERSIONE",
            "trillo.vecchio-1",
            "appunti.txt",
        ] {
            std::fs::write(dir.path().join(f), b"x").unwrap();
        }
        let mut ours: Vec<_> = our_files(dir.path())
            .into_iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        ours.sort();
        assert_eq!(
            ours,
            ["VERSIONE", "trillo", "trillo-setup", "trillo.vecchio-1"]
        );
    }

    #[test]
    fn labels() {
        assert_eq!(size_label(25 * 1024 * 1024 - 10), "Circa 25 MB di spazio");
        assert_eq!(install_tasks().len(), 4);
        assert_eq!(uninstall_tasks(true).len(), 4);
    }
}
