//! The icon next to the clock (`ui/tray.slint`). While "Resta attivo quando
//! chiudi" is on, closing the window leaves Trillo running here: the window
//! is destroyed (see `main.rs`, `SLINT_DESTROY_WINDOW_ON_HIDE`), nothing is
//! drawn, and only the connection to the server stays, so messages, trilli
//! and calls still arrive with their notification and sound. A click on the
//! icon, or "Apri Trillo" in its menu, brings the window back; "Esci da
//! Trillo" closes it for good.
//!
//! On Linux the icon is a StatusNotifierItem (KDE Plasma shows it as is;
//! GNOME needs the AppIndicator extension). Without a tray Trillo still runs
//! and comes back from its notifications or by starting it again.

use std::cell::RefCell;

use crate::TrayIcon;

thread_local! {
    static TRAY: RefCell<Option<TrayIcon>> = const { RefCell::new(None) };
}

/// Puts the icon next to the clock (once).
pub fn start() {
    TRAY.with(|t| {
        if t.borrow().is_some() {
            return;
        }
        match TrayIcon::new() {
            Ok(tray) => {
                tray.on_open(crate::chat::bring_back);
                tray.on_quit(crate::chat::quit);
                *t.borrow_mut() = Some(tray);
            }
            Err(e) => tracing::warn!("icona vicino all'orologio non creata: {e}"),
        }
    });
}

/// Takes the icon away ("Resta attivo quando chiudi" turned off).
pub fn stop() {
    TRAY.with(|t| t.borrow_mut().take());
}

/// The dot on the icon and its hover text: how many chats wait to be read.
pub fn set_unread(chats: usize) {
    TRAY.with(|t| {
        if let Some(tray) = t.borrow().as_ref() {
            tray.set_unread(chats > 0);
            tray.set_hint(
                match chats {
                    0 => "Trillo".to_string(),
                    1 => "Trillo · 1 chat da leggere".to_string(),
                    n => format!("Trillo · {n} chat da leggere"),
                }
                .into(),
            );
        }
    });
}

/// A moment after the window is gone (its drawing surface and its frames
/// freed), gives the memory Trillo no longer uses back to the system: what
/// the window needs comes back when it opens again.
pub fn trim_soon() {
    slint::Timer::single_shot(std::time::Duration::from_secs(2), trim);
}

fn trim() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: only asks the allocator to return its free pages.
    unsafe {
        libc::malloc_trim(0);
    }
    #[cfg(windows)]
    // SAFETY: the process's own pseudo-handle; pages not in use leave the
    // working set and come back on their own when touched.
    unsafe {
        use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        K32EmptyWorkingSet(GetCurrentProcess());
    }
}
