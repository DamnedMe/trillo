//! How the desktop recognises Trillo's windows. On Linux the window says it
//! is "trillo", so KDE and GNOME match it to `trillo.desktop` (icon, taskbar,
//! notifications). On Windows the process takes the AppUserModelID that the
//! installer writes on the Start menu shortcut, so the taskbar groups it
//! with a pinned Trillo and toasts are titled "Trillo".

/// The id on the installer's Start menu shortcut (trillo-installer's
/// windows.rs).
#[cfg(windows)]
pub const APP_ID: &str = "Trillo.Trillo";

/// Once, at start, before any window.
pub fn set_process() {
    #[cfg(windows)]
    unsafe {
        let id: Vec<u16> = APP_ID.encode_utf16().chain(Some(0)).collect();
        windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(id.as_ptr());
    }
}

/// After creating a window and before showing it (Slint needs a window
/// before it accepts the id).
pub fn name_windows() {
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = slint::set_xdg_app_id("trillo");
}

/// Whether Windows knows the id: toasts with an id that no Start menu
/// shortcut carries are dropped silently, so without the installer
/// notifications keep the default sender.
#[cfg(windows)]
pub fn installed_shortcut() -> bool {
    dirs::data_dir()
        .map(|d| d.join(r"Microsoft\Windows\Start Menu\Programs\Trillo.lnk"))
        .is_some_and(|p| p.exists())
}
