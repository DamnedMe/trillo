//! Windows 11: a per-user install, no administrator needed. The app goes to
//! `%LOCALAPPDATA%\Programs\Trillo`, with a Start menu shortcut carrying
//! Trillo's AppUserModelID (so notifications say "Trillo"), an entry in
//! "App installate" and, if chosen, a desktop shortcut and autostart.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
    RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegGetValueW,
    RegOpenKeyExW, RegSetValueExW,
};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{HSTRING, Interface, PCWSTR};

use crate::install::{Installed, Options, VERSION};

/// The same id the app gives itself at start (trillo-desktop's main.rs).
pub const APP_ID: &str = "Trillo.Trillo";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Trillo";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

pub fn default_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from(r"C:\"))
        .join("Programs")
        .join("Trillo")
}

fn start_menu_link() -> Option<PathBuf> {
    Some(
        dirs::data_dir()?
            .join(r"Microsoft\Windows\Start Menu\Programs")
            .join("Trillo.lnk"),
    )
}

fn desktop_link() -> Option<PathBuf> {
    Some(dirs::desktop_dir()?.join("Trillo.lnk"))
}

// ---- registry --------------------------------------------------------------

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn create_key(path: &str) -> Result<Key> {
    let mut key = HKEY::default();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(path),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        )
    };
    if status != ERROR_SUCCESS {
        anyhow::bail!("registro non scrivibile ({path}): {status:?}");
    }
    Ok(Key(key))
}

fn set_string(key: &Key, name: &str, value: &str) -> Result<()> {
    let data = wide(value);
    let bytes = unsafe { std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), data.len() * 2) };
    let status = unsafe { RegSetValueExW(key.0, &HSTRING::from(name), None, REG_SZ, Some(bytes)) };
    if status != ERROR_SUCCESS {
        anyhow::bail!("registro non scrivibile ({name}): {status:?}");
    }
    Ok(())
}

fn set_dword(key: &Key, name: &str, value: u32) -> Result<()> {
    let bytes = value.to_le_bytes();
    let status =
        unsafe { RegSetValueExW(key.0, &HSTRING::from(name), None, REG_DWORD, Some(&bytes)) };
    if status != ERROR_SUCCESS {
        anyhow::bail!("registro non scrivibile ({name}): {status:?}");
    }
    Ok(())
}

fn get_string(path: &str, name: &str) -> Option<String> {
    let mut key = HKEY::default();
    let opened = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(path),
            None,
            KEY_READ,
            &mut key,
        )
    };
    if opened != ERROR_SUCCESS {
        return None;
    }
    let key = Key(key);
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            key.0,
            PCWSTR::null(),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let chars = (len as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..chars.min(buf.len())]))
}

pub fn installed() -> Option<Installed> {
    let dir = PathBuf::from(get_string(UNINSTALL_KEY, "InstallLocation")?);
    let version = get_string(UNINSTALL_KEY, "DisplayVersion").unwrap_or_default();
    dir.exists().then_some(Installed { dir, version })
}

// ---- shortcuts -------------------------------------------------------------

/// A `.lnk` that starts the app, tagged with Trillo's AppUserModelID.
fn shortcut(at: &Path, app: &Path, args: &str, description: &str) -> Result<()> {
    if let Some(parent) = at.parent() {
        std::fs::create_dir_all(parent)?;
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(app.as_os_str()))?;
        link.SetArguments(&HSTRING::from(args))?;
        link.SetDescription(&HSTRING::from(description))?;
        link.SetIconLocation(&HSTRING::from(app.as_os_str()), 0)?;
        if let Some(dir) = app.parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        }
        let store: IPropertyStore = link.cast()?;
        store.SetValue(&PKEY_AppUserModel_ID, &PROPVARIANT::from(APP_ID))?;
        store.Commit()?;
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(at.as_os_str()), true)?;
    }
    Ok(())
}

pub fn register(opts: &Options, app: &Path, setup: &Path) -> Result<()> {
    if let Some(start) = start_menu_link() {
        shortcut(&start, app, "", "Chat, chiamate e trilli del team").context("menu Start")?;
    }
    if let Some(desk) = desktop_link() {
        if opts.shortcut {
            shortcut(&desk, app, "", "Chat, chiamate e trilli del team").context("desktop")?;
        } else {
            let _ = std::fs::remove_file(desk);
        }
    }

    let run = create_key(RUN_KEY)?;
    if opts.autostart {
        set_string(
            &run,
            "Trillo",
            &format!("\"{}\" --minimized", app.display()),
        )?;
    } else {
        unsafe {
            let _ = RegDeleteValueW(run.0, &HSTRING::from("Trillo"));
        }
    }

    // "Impostazioni > App > App installate".
    let size_kb = std::fs::metadata(app).map(|m| m.len() / 1024).unwrap_or(0)
        + std::fs::metadata(setup)
            .map(|m| m.len() / 1024)
            .unwrap_or(0);
    let key = create_key(UNINSTALL_KEY)?;
    set_string(&key, "DisplayName", "Trillo")?;
    set_string(&key, "DisplayVersion", VERSION)?;
    set_string(&key, "Publisher", "Trillo")?;
    set_string(&key, "DisplayIcon", &app.display().to_string())?;
    set_string(&key, "InstallLocation", &opts.dir.display().to_string())?;
    set_string(
        &key,
        "UninstallString",
        &format!("\"{}\" --uninstall", setup.display()),
    )?;
    set_dword(&key, "EstimatedSize", size_kb.min(u32::MAX as u64) as u32)?;
    set_dword(&key, "NoModify", 1)?;
    set_dword(&key, "NoRepair", 1)?;
    Ok(())
}

pub fn unregister(_dir: &Path) -> Result<()> {
    for link in [start_menu_link(), desktop_link()].into_iter().flatten() {
        let _ = std::fs::remove_file(link);
    }
    unsafe {
        if let Ok(run) = create_key(RUN_KEY) {
            let _ = RegDeleteValueW(run.0, &HSTRING::from("Trillo"));
        }
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(UNINSTALL_KEY));
    }
    Ok(())
}

/// Removes what the installer put in the folder, and the folder if nothing
/// else is in it. The uninstaller cannot delete itself while it runs, so a
/// hidden `cmd` finishes the job a moment after it closes.
pub fn remove_files(dir: &Path) -> Result<()> {
    let me = std::env::current_exe().ok();
    let mut left_running = None;
    for f in crate::install::our_files(dir) {
        if me
            .as_ref()
            .is_some_and(|m| crate::install::same_file(m, &f))
        {
            left_running = Some(f);
        } else {
            std::fs::remove_file(&f)?;
        }
    }
    let Some(me) = left_running else {
        let _ = std::fs::remove_dir(dir);
        return Ok(());
    };
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("cmd")
        .args([
            "/C",
            &format!(
                "ping -n 3 127.0.0.1 >NUL & del /F /Q \"{}\" & rmdir \"{}\"",
                me.display(),
                dir.display()
            ),
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .context("pulizia finale non avviata")?;
    Ok(())
}

/// Chats, keys and settings (see trillo-desktop's settings.rs).
pub fn data_dirs() -> Vec<PathBuf> {
    [dirs::data_local_dir(), dirs::config_dir()]
        .into_iter()
        .flatten()
        .map(|d| d.join("Trillo"))
        .collect()
}

/// (autostart, desktop shortcut) as they are now.
pub fn current_choices() -> (bool, bool) {
    (
        get_string(RUN_KEY, "Trillo").is_some(),
        desktop_link().is_some_and(|p| p.exists()),
    )
}

pub fn is_running(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return false;
        };
        let still = WaitForSingleObject(handle, 0) == WAIT_TIMEOUT;
        let _ = CloseHandle(handle);
        still
    }
}

/// Asks a running Trillo to close (like clicking its X), then waits a bit.
pub fn close_running() {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let asked = std::process::Command::new("taskkill")
        .args(["/IM", "trillo.exe"])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success());
    if asked {
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
}
