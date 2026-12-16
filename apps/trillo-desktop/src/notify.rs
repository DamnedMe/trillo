//! Desktop notifications for messages and trilli that arrive while Trillo
//! is in the background (D-Bus on Linux, toasts on Windows).

use slint::ComponentHandle;

use crate::MainWindow;

/// Whether the window is in front. `None` when the platform cannot tell.
pub fn window_active(window: &MainWindow) -> Option<bool> {
    use slint::winit_030::WinitWindowAccessor;
    // Closed into the icon next to the clock, or minimized.
    if !window.window().is_visible() || window.window().is_minimized() {
        return Some(false);
    }
    window.window().with_winit_window(|w| w.has_focus())
}

/// Shows a notification without blocking the window. `on_click` runs on
/// the UI thread when the person clicks it (where the desktop supports it).
pub fn show(title: String, body: String, on_click: impl FnOnce() + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("trillo-notify".into())
        .spawn(move || {
            let mut n = notify_rust::Notification::new();
            n.appname("Trillo")
                .summary(&title)
                .body(&body)
                .timeout(notify_rust::Timeout::Milliseconds(8000));
            #[cfg(windows)]
            if crate::identity::installed_shortcut() {
                n.app_id(crate::identity::APP_ID);
            }
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                n.action("default", "Apri")
                    .hint(notify_rust::Hint::Category("im.received".into()))
                    .icon("trillo");
            }
            match n.show() {
                #[cfg(all(unix, not(target_os = "macos")))]
                Ok(handle) => handle.wait_for_action(|action| {
                    if action == "default" {
                        let _ = slint::invoke_from_event_loop(on_click);
                    }
                }),
                // A click on the toast while it is on screen (the thread
                // waits until it is clicked, closed or gone by itself).
                #[cfg(windows)]
                Ok(handle) => {
                    let _ = handle.wait_for_response(|r: &notify_rust::NotificationResponse| {
                        if *r == notify_rust::NotificationResponse::Default {
                            let _ = slint::invoke_from_event_loop(on_click);
                        }
                    });
                }
                #[cfg(target_os = "macos")]
                Ok(_) => drop(on_click),
                Err(e) => tracing::debug!("notifica non mostrata: {e}"),
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("notifiche: {e}");
    }
}

/// Brings the window to the front (after a click on a notification).
pub fn raise(window: &MainWindow) {
    use slint::winit_030::WinitWindowAccessor;
    window.window().set_minimized(false);
    let _ = window.show();
    window.window().with_winit_window(|w| w.focus_window());
}
