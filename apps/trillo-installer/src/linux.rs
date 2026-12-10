//! Linux (CachyOS, KDE and GNOME): everything stays in the home folder, no
//! administrator needed. The app goes to `~/.local/lib/trillo`, with a link
//! in `~/.local/bin`, an entry in the applications menu and its icons.

use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::install::{Installed, Options, VERSION};

static ICON_PNG: &[u8] = include_bytes!("../../trillo-desktop/assets/trillo.png");
static ICON_SVG: &[u8] = include_bytes!("../../trillo-desktop/assets/trillo-icon.svg");

fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

fn data_home() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| home().join(".local/share"))
}

fn config_home() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| home().join(".config"))
}

pub fn default_dir() -> PathBuf {
    home().join(".local/lib/trillo")
}

fn version_file(dir: &Path) -> PathBuf {
    dir.join("VERSIONE")
}

/// Where the menu entry says the app is: the folder chosen last time.
fn menu_entry() -> PathBuf {
    data_home().join("applications/trillo.desktop")
}

fn autostart_entry() -> PathBuf {
    config_home().join("autostart/trillo.desktop")
}

fn desktop_icon() -> Option<PathBuf> {
    dirs::desktop_dir().map(|d| d.join("trillo.desktop"))
}

fn bin_link() -> PathBuf {
    home().join(".local/bin/trillo")
}

fn icon_paths() -> [(PathBuf, &'static [u8]); 2] {
    let icons = data_home().join("icons/hicolor");
    [
        (icons.join("256x256/apps/trillo.png"), ICON_PNG),
        (icons.join("scalable/apps/trillo.svg"), ICON_SVG),
    ]
}

pub fn installed() -> Option<Installed> {
    let text = std::fs::read_to_string(menu_entry()).ok()?;
    let dir = text
        .lines()
        .find_map(|l| l.strip_prefix("X-Trillo-Dir="))
        .map(PathBuf::from)?;
    let version = std::fs::read_to_string(version_file(&dir)).ok()?;
    Some(Installed {
        dir,
        version: version.trim().to_string(),
    })
}

/// The `.desktop` file: menu, desktop icon and autostart share it.
fn entry(app: &Path, setup: &Path, dir: &Path, autostart: bool) -> String {
    let exec = if autostart {
        format!("\"{}\" --minimized", app.display())
    } else {
        format!("\"{}\"", app.display())
    };
    let mut s = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Trillo\n\
         GenericName=Chat del team\n\
         Comment=Messaggi, chiamate e trilli per il team, cifrati end-to-end\n\
         Exec={exec}\n\
         Icon=trillo\n\
         Terminal=false\n\
         Categories=Network;InstantMessaging;Chat;\n\
         Keywords=chat;chiamata;videochiamata;team;trillo;\n\
         StartupNotify=true\n\
         StartupWMClass=trillo\n\
         X-Trillo-Dir={}\n",
        dir.display()
    );
    if autostart {
        s.push_str("X-GNOME-Autostart-enabled=true\n");
    } else {
        s.push_str(&format!(
            "Actions=disinstalla;\n\n\
             [Desktop Action disinstalla]\n\
             Name=Disinstalla Trillo\n\
             Exec=\"{}\" --uninstall\n",
            setup.display()
        ));
    }
    s
}

fn write(path: &Path, text: &[u8], executable: bool) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text)?;
    if executable {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

pub fn register(opts: &Options, app: &Path, setup: &Path) -> Result<()> {
    std::fs::write(version_file(&opts.dir), VERSION)?;
    for (path, bytes) in icon_paths() {
        write(&path, bytes, false)?;
    }
    write(
        &menu_entry(),
        entry(app, setup, &opts.dir, false).as_bytes(),
        false,
    )?;
    // `trillo` from a terminal too.
    let link = bin_link();
    let _ = std::fs::remove_file(&link);
    if let Some(parent) = link.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::os::unix::fs::symlink(app, &link)?;

    let auto = autostart_entry();
    if opts.autostart {
        write(&auto, entry(app, setup, &opts.dir, true).as_bytes(), false)?;
    } else {
        let _ = std::fs::remove_file(&auto);
    }
    if let Some(icon) = desktop_icon() {
        if opts.shortcut && icon.parent().is_some_and(|d| d.is_dir()) {
            write(&icon, entry(app, setup, &opts.dir, false).as_bytes(), true)?;
        } else {
            let _ = std::fs::remove_file(&icon);
        }
    }
    // Menus pick up the new entry at once (harmless if missing).
    let _ = std::process::Command::new("update-desktop-database")
        .arg(data_home().join("applications"))
        .status();
    Ok(())
}

pub fn unregister(_dir: &Path) -> Result<()> {
    let mut paths = vec![menu_entry(), autostart_entry(), bin_link()];
    paths.extend(desktop_icon());
    paths.extend(icon_paths().into_iter().map(|(p, _)| p));
    for p in paths {
        let _ = std::fs::remove_file(p);
    }
    Ok(())
}

pub fn remove_files(dir: &Path) -> Result<()> {
    // Linux lets a running program delete its own file.
    for f in crate::install::our_files(dir) {
        std::fs::remove_file(f)?;
    }
    // Only if nothing else is left in it.
    let _ = std::fs::remove_dir(dir);
    Ok(())
}

/// Chats, keys and settings (see trillo-desktop's settings.rs).
pub fn data_dirs() -> Vec<PathBuf> {
    vec![data_home().join("trillo"), config_home().join("trillo")]
}

/// (autostart, desktop icon) as they are now.
pub fn current_choices() -> (bool, bool) {
    (
        autostart_entry().exists(),
        desktop_icon().is_some_and(|p| p.exists()),
    )
}

pub fn is_running(pid: u32) -> bool {
    // "pid (name) S …": a zombie (Z) has already closed its window and files.
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|s| s.rsplit_once(") ").map(|(_, rest)| !rest.starts_with('Z')))
        .unwrap_or(false)
}

/// Closes a running Trillo so its file can be replaced cleanly.
pub fn close_running() {
    let _ = std::process::Command::new("pkill")
        .args(["-TERM", "-x", "trillo"])
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_entry_has_what_menus_need() {
        let e = entry(
            Path::new("/home/a/.local/lib/trillo/trillo"),
            Path::new("/home/a/.local/lib/trillo/trillo-setup"),
            Path::new("/home/a/.local/lib/trillo"),
            false,
        );
        assert!(e.contains("Exec=\"/home/a/.local/lib/trillo/trillo\"\n"));
        assert!(e.contains("Icon=trillo"));
        assert!(e.contains("X-Trillo-Dir=/home/a/.local/lib/trillo"));
        assert!(e.contains("--uninstall"));
        let auto = entry(
            Path::new("/x/trillo"),
            Path::new("/x/s"),
            Path::new("/x"),
            true,
        );
        assert!(auto.contains("--minimized"));
        assert!(!auto.contains("Actions="));
    }
}
