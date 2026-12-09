//! Trillo desktop app. In phase 2 it is the video-call prototype.
//!
//! Usage:
//! - `trillo` starts the offline demo (your camera plus four simulated colleagues);
//! - `trillo --server http://HOST:8080 --secret CODE --room team --name "Luca Moretti"`
//!   asks `trillo-server` for a token and joins a real call;
//! - `trillo --livekit ws://HOST:7880 --token TOKEN` joins with a ready token.
//!
//! Add `--key PASSPHRASE` (same for everybody) to encrypt the call end to end.
//! Add `--dark` to start with the dark theme.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod call;
mod config;

slint::include_modules!();

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let config = match config::Config::from_args(std::env::args().skip(1)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}\n\n{}", config::USAGE);
            std::process::exit(2);
        }
    };
    call::run(config)
}
