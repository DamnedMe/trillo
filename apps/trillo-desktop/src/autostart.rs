//! "Avvia con il computer": Trillo starts with the session, in the icon
//! next to the clock (`--minimized`), so messages arrive from the start.
//!
//! The same entry the installer writes when its box is ticked: the `Run`
//! key of the user's registry on Windows, `~/.config/autostart` on Linux.
//! The installer keeps it as it finds it when it updates Trillo, so the
//! choice made here lasts.

use std::path::PathBuf;

/// Whether Trillo starts with the computer.
pub fn is_on() -> bool {
    imp::is_on()
}

/// Turns starting with the computer on or off, for this program.
pub fn set(on: bool) -> std::io::Result<()> {
    let app = std::env::current_exe()?;
    imp::set(on, app)
}

#[cfg(windows)]
mod imp {
    use std::path::PathBuf;

    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RegCloseKey,
        RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "Trillo";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn is_on() -> bool {
        let mut key: HKEY = std::ptr::null_mut();
        let key_name = wide(RUN_KEY);
        let name = wide(NAME);
        unsafe {
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                key_name.as_ptr(),
                0,
                KEY_QUERY_VALUE,
                &mut key,
            ) != ERROR_SUCCESS
            {
                return false;
            }
            let found = RegQueryValueExW(
                key,
                name.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) == ERROR_SUCCESS;
            RegCloseKey(key);
            found
        }
    }

    pub fn set(on: bool, app: PathBuf) -> std::io::Result<()> {
        let mut key: HKEY = std::ptr::null_mut();
        let key_name = wide(RUN_KEY);
        let name = wide(NAME);
        // The key is there in every Windows profile.
        unsafe {
            let opened = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                key_name.as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut key,
            );
            if opened != ERROR_SUCCESS {
                return Err(std::io::Error::from_raw_os_error(opened as i32));
            }
            let done = if on {
                let command = wide(&format!("\"{}\" --minimized", app.display()));
                RegSetValueExW(
                    key,
                    name.as_ptr(),
                    0,
                    REG_SZ,
                    command.as_ptr().cast(),
                    (command.len() * 2) as u32,
                )
            } else {
                match RegDeleteValueW(key, name.as_ptr()) {
                    // Already off.
                    2 => ERROR_SUCCESS,
                    other => other,
                }
            };
            RegCloseKey(key);
            if done != ERROR_SUCCESS {
                return Err(std::io::Error::from_raw_os_error(done as i32));
            }
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::PathBuf;

    use super::entry;

    pub fn is_on() -> bool {
        entry().is_some_and(|p| p.exists())
    }

    pub fn set(on: bool, app: PathBuf) -> std::io::Result<()> {
        let Some(path) = entry() else {
            return Err(std::io::Error::other(
                "cartella di avvio automatico non trovata",
            ));
        };
        if !on {
            return match std::fs::remove_file(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            };
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(
            &path,
            format!(
                "[Desktop Entry]\n\
                 Type=Application\n\
                 Name=Trillo\n\
                 GenericName=Chat del team\n\
                 Comment=Messaggi, chiamate e trilli per il team, cifrati end-to-end\n\
                 Exec=\"{}\" --minimized\n\
                 Icon=trillo\n\
                 Terminal=false\n\
                 Categories=Network;InstantMessaging;Chat;\n\
                 StartupWMClass=trillo\n\
                 X-GNOME-Autostart-enabled=true\n",
                app.display()
            ),
        )
    }
}

/// The autostart entry on Linux, where the installer puts it too.
#[cfg_attr(windows, allow(dead_code))]
fn entry() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("autostart").join("trillo.desktop"))
}
