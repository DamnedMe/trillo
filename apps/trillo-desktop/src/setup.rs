//! The first-start window ("Benvenuto in Trillo"), also used to edit the
//! settings from the end-of-call card.
//!
//! "Entra" checks the server and the team code before saving, so a typo
//! shows up here rather than as a failed call.

use std::cell::RefCell;

use slint::ComponentHandle;

use crate::SetupWindow;
use crate::config::{Config, Mode};
use crate::settings::{self, Settings};

thread_local! {
    /// Keeps the window alive while it is open.
    static SETUP: RefCell<Option<SetupWindow>> = const { RefCell::new(None) };
}

/// Shows the window filled with `initial`. `editing` switches the texts and
/// turns "Prova la demo" into "Annulla".
pub fn open(initial: Settings, editing: bool) -> anyhow::Result<()> {
    if let Some(open) = SETUP.with(|s| s.borrow().as_ref().map(|w| w.clone_strong())) {
        open.show()?;
        return Ok(());
    }
    let window = SetupWindow::new()?;
    crate::identity::name_windows();
    window.set_dark(initial.dark);
    window.set_name(initial.name.clone().into());
    window.set_server(initial.server.clone().into());
    window.set_team_secret(initial.team_secret.clone().into());
    window.set_editing(editing);

    let w = window.as_weak();
    window.on_save(move || {
        let Some(w) = w.upgrade() else { return };
        // What this window does not show (the key for stickers) is kept.
        let settings = Settings {
            name: w.get_name().into(),
            server: w.get_server().into(),
            team_secret: w.get_team_secret().into(),
            call_key: String::new(),
            dark: w.get_dark(),
            ..initial.clone()
        }
        .normalized();
        w.set_busy(true);
        w.set_error("".into());
        let weak = w.as_weak();
        std::thread::spawn(move || {
            let checked = crate::call::check_server(&settings.to_config());
            let _ = slint::invoke_from_event_loop(move || {
                let Some(w) = weak.upgrade() else { return };
                w.set_busy(false);
                let saved = checked.and_then(|()| {
                    settings::save(&settings).map_err(|e| format!("impostazioni non salvate: {e}"))
                });
                match saved {
                    Ok(()) => start_chat(settings),
                    Err(e) => w.set_error(e.into()),
                }
            });
        });
    });

    let w = window.as_weak();
    window.on_demo(move || {
        let dark = w.upgrade().is_some_and(|w| w.get_dark());
        start_call(Config {
            mode: Mode::Demo,
            room: "team".into(),
            name: crate::config::default_name(),
            key: None,
            call_key: None,
            title: None,
            camera: true,
            dark,
        });
    });
    window.on_cancel(close);
    window.window().on_close_requested(|| {
        close();
        slint::CloseRequestResponse::HideWindow
    });

    window.show()?;
    SETUP.with(|s| *s.borrow_mut() = Some(window));
    Ok(())
}

/// Opens the main window with the saved settings, then closes this one (in
/// this order, so the event loop never sees zero windows and quits).
fn start_chat(settings: Settings) {
    crate::chat::close();
    match crate::chat::open(settings, true) {
        Ok(()) => close(),
        Err(e) => {
            if let Some(w) = SETUP.with(|s| s.borrow().as_ref().map(|w| w.clone_strong())) {
                w.set_error(format!("finestra principale non aperta: {e}").into());
            }
        }
    }
}

/// Opens the demo call, then closes this window.
fn start_call(config: Config) {
    match crate::call::open(config) {
        Ok(()) => close(),
        Err(e) => {
            if let Some(w) = SETUP.with(|s| s.borrow().as_ref().map(|w| w.clone_strong())) {
                w.set_error(format!("finestra della chiamata non aperta: {e}").into());
            }
        }
    }
}

fn close() {
    if let Some(w) = SETUP.with(|s| s.borrow_mut().take()) {
        let _ = w.hide();
    }
    // Cancelled with nothing else open: Trillo ends.
    slint::Timer::single_shot(std::time::Duration::ZERO, crate::chat::quit_if_idle);
}

/// Whether the settings window is open.
pub fn is_open() -> bool {
    SETUP.with(|s| s.try_borrow().map_or(true, |s| s.is_some()))
}
