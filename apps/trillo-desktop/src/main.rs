//! Trillo desktop app. In phase 2 it is the video-call prototype.
//!
//! Started with no options, it shows the first-start window once, saves the
//! settings (see `settings.rs`) and from then on opens straight into the call.
//!
//! Options, mostly for development:
//! - `--setup` shows the settings window again;
//! - `--demo` starts the offline demo (your camera plus four simulated colleagues);
//! - `--server URL --secret CODE --room team --name "Luca Moretti" [--key PASSPHRASE]`
//!   joins a real call without touching the saved settings;
//! - `--livekit ws://HOST:7880 --token TOKEN` joins with a ready token;
//! - `--dark` starts with the dark theme.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod call;
mod config;
mod settings;
mod setup;

slint::include_modules!();

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dark = args.iter().any(|a| a == "--dark");
    let saved = settings::load();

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
    } else if let Some(saved) = saved {
        call::open(saved.to_config())?;
    } else {
        setup::open(settings::Settings::first_start(dark), false)?;
    }

    slint::run_event_loop()?;
    call::shutdown();
    Ok(())
}
