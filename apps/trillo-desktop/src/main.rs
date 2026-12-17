//! Trillo desktop app: encrypted team chat, calls started from a chat.
//!
//! Started with no options, it shows the first-start window once, saves the
//! settings (see `settings.rs`) and from then on opens the main window
//! (`chat.rs`), whose data comes from the engine thread (`engine.rs`).
//!
//! Options, mostly for development:
//! - `--setup` shows the settings window again;
//! - `--demo` starts the offline call demo (your camera plus four simulated colleagues);
//! - `--server URL --secret CODE --room team --name "Luca Moretti" [--key PASSPHRASE]`
//!   joins a real call without touching the saved settings;
//! - `--livekit ws://HOST:7880 --token TOKEN` joins with a ready token;
//! - `--dark` starts with the dark theme.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod attach;
mod autostart;
mod calendar;
mod call;
mod chat;
mod config;
mod devices;
mod document;
mod drag_out;
mod emoji;
mod emoji_font;
mod engine;
mod files;
mod identity;
mod instance;
mod links;
mod media;
mod notify;
mod opener;
mod photo;
mod picker;
mod settings;
mod setup;
mod stickers;
mod tray;
mod update;
mod video;
mod voice;
#[cfg(target_os = "linux")]
mod wayland_drop;
mod widgets;
mod zoom;

slint::include_modules!();

/// The main window draws its own title bar (`no-frame`). On Windows such a
/// window gets no shadow and square corners unless asked for: ask for the
/// same ones a framed window has. Windows with a frame are not affected.
/// The main window, which rounds itself, turns both off (`own_corners`).
fn select_backend() {
    #[cfg(windows)]
    {
        use slint::winit_030::winit::platform::windows::{
            CornerPreference, WindowAttributesExtWindows,
        };
        let selected = slint::BackendSelector::new()
            .with_winit_window_attributes_hook(|attributes| {
                attributes
                    .with_undecorated_shadow(true)
                    .with_corner_preference(CornerPreference::Round)
            })
            .select();
        if let Err(e) = selected {
            tracing::warn!("window shadow not available: {e}");
        }
    }
}

/// The main window draws its own rounded corners (`frame` in main.slint),
/// rounder than the 8 px Windows 11 gives. So Windows must neither round it
/// nor draw its shadow there, which follows the square window and would show
/// past our corners. Only this window: the others keep their system frame
/// and what `select_backend` gives them. Called on its resizes; done once
/// for each system window.
pub fn own_corners(window: &slint::Window) {
    #[cfg(windows)]
    {
        use slint::winit_030::WinitWindowAccessor;
        use slint::winit_030::winit::platform::windows::{CornerPreference, WindowExtWindows};
        use slint::winit_030::winit::window::WindowId;
        // Once per system window: closing into the icon next to the clock
        // destroys it, and opening again makes a new one.
        static DONE: std::sync::Mutex<Option<WindowId>> = std::sync::Mutex::new(None);
        window.with_winit_window(|w| {
            let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
            if *done != Some(w.id()) {
                *done = Some(w.id());
                w.set_undecorated_shadow(false);
                w.set_corner_preference(CornerPreference::DoNotRound);
            }
        });
    }
    #[cfg(not(windows))]
    let _ = window;
}

fn main() -> anyhow::Result<()> {
    // The PDF reader of the file search (files.rs): no window, no logging.
    if std::env::args().nth(1).as_deref() == Some(files::PDF_ARG) {
        std::process::exit(files::pdf_child());
    }
    // Two rustls providers are compiled in (ureq brings aws-lc-rs, LiveKit's
    // TLS brings ring): without a choice the first TLS connection that asks
    // for the default (the live socket, a call) panics.
    // A hidden window is destroyed, not only hidden (Wayland always does
    // this): closed into the icon next to the clock, Trillo keeps no drawing
    // surface and draws nothing (see `tray.rs`). Before any other thread.
    // SAFETY: no other thread runs yet.
    unsafe { std::env::set_var("SLINT_DESTROY_WINDOW_ON_HIDE", "1") };
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    emoji_font::install();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    select_backend();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // Started with the computer (autostart): open in the background, in the
    // icon next to the clock, ready for messages and trilli.
    let minimized = args.iter().any(|a| a == "--minimized");
    args.retain(|a| a != "--minimized");
    identity::set_process();
    let dark = args.iter().any(|a| a == "--dark");
    let saved = settings::load();

    // The usual start (no options): one Trillo at a time. Another one
    // running is asked for its window, and this one ends.
    let _instance = if args.is_empty() {
        let woken = || {
            let _ = slint::invoke_from_event_loop(chat::bring_back);
        };
        match instance::claim(&settings::data_dir(), woken) {
            instance::Claim::First(held) => Some(held),
            instance::Claim::Woken => return Ok(()),
            instance::Claim::Busy => {
                tracing::warn!("un altro Trillo è aperto ma non risponde");
                return Ok(());
            }
        }
    } else {
        None
    };

    // Calls started from options end with their window; everything else
    // ends when asked (the main window can close into the icon next to the
    // clock and keep Trillo running: see `chat::quit_if_idle`).
    let mut until_quit = true;
    if args.iter().any(|a| a == "--setup") {
        let editing = saved.is_some();
        setup::open(
            saved.unwrap_or_else(|| settings::Settings::first_start(dark)),
            editing,
        )?;
    } else if !args.is_empty() {
        let config = match config::Config::from_args(args) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("{e}\n\n{}", config::USAGE);
                std::process::exit(2);
            }
        };
        call::open(config)?;
        until_quit = false;
    } else if let Some(saved) = saved {
        // A release downloaded last time: the installer takes over and
        // starts the new version.
        if update::apply_at_start(minimized) {
            return Ok(());
        }
        // With the computer: straight into the icon next to the clock, or,
        // when Trillo should not stay running, minimized as before.
        let in_tray = minimized && saved.keep_running;
        chat::open(saved, !in_tray)?;
        if minimized && !in_tray {
            chat::minimize();
        }
    } else {
        setup::open(settings::Settings::first_start(dark), false)?;
    }

    if until_quit {
        slint::run_event_loop_until_quit()?;
    } else {
        slint::run_event_loop()?;
    }
    call::shutdown();
    chat::shutdown();
    Ok(())
}
