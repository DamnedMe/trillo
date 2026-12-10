//! Trillo's installer: one window, four steps (welcome, options, install,
//! done), the same on Windows 11 and on Linux. Run with `--uninstall` it
//! removes Trillo instead; "App installate" and the menu entry start it so.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod install;
mod payload;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let uninstalling = args.iter().any(|a| a == "--uninstall");
    // Started by the app (`--update --wait PID`): update it without asking.
    let wait_pid: Option<u32> = args
        .iter()
        .position(|a| a == "--wait")
        .and_then(|i| args.get(i + 1))
        .and_then(|p| p.parse().ok());
    let minimized = args.iter().any(|a| a == "--minimized");
    let ui = InstallerWindow::new()?;

    let existing = install::installed();
    let auto = !uninstalling && existing.is_some() && args.iter().any(|a| a == "--update");
    let dir = Arc::new(Mutex::new(
        existing
            .as_ref()
            .map(|i| i.dir.clone())
            .unwrap_or_else(install::default_dir),
    ));
    // Set when installing worked: what "Apri Trillo" starts.
    let app: Arc<Mutex<Option<PathBuf>>> = Arc::default();

    ui.set_uninstalling(uninstalling);
    ui.set_auto(auto);
    ui.set_open_after(auto);
    ui.set_windows(cfg!(windows));
    ui.set_os_name(if cfg!(windows) { "Windows 11" } else { "Linux" }.into());
    ui.set_version(install::VERSION.into());
    ui.set_size(install::size_label(payload::size()).into());
    ui.set_updating(!uninstalling && existing.is_some());
    if let Some(old) = &existing {
        ui.set_old_version(old.version.clone().into());
    }
    ui.set_path(shown_path(&dir.lock().unwrap()).into());
    ui.set_tasks(tasks(if uninstalling {
        install::uninstall_tasks(false)
    } else {
        install::install_tasks()
    }));

    ui.on_change_folder({
        let ui = ui.as_weak();
        let dir = dir.clone();
        move || {
            let current = dir.lock().unwrap().clone();
            let start = current.parent().map(PathBuf::from).unwrap_or(current);
            let Some(picked) = rfd::FileDialog::new()
                .set_title("Dove installo Trillo?")
                .set_directory(start)
                .pick_folder()
            else {
                return;
            };
            // Always a folder of its own, never straight into "Documenti".
            let chosen = if picked
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("trillo"))
            {
                picked
            } else {
                picked.join("Trillo")
            };
            if let Some(ui) = ui.upgrade() {
                ui.set_path(shown_path(&chosen).into());
            }
            *dir.lock().unwrap() = chosen;
        }
    });

    ui.on_start({
        let ui_weak = ui.as_weak();
        let dir = dir.clone();
        let app = app.clone();
        move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ui.set_error(SharedString::new());
            ui.set_progress(0.0);
            ui.set_task(0);
            ui.set_step(2);
            let remove_data = ui.get_remove_data();
            if uninstalling {
                ui.set_tasks(tasks(install::uninstall_tasks(remove_data)));
            }
            let opts = if auto {
                install::current_options(dir.lock().unwrap().clone())
            } else {
                install::Options {
                    dir: dir.lock().unwrap().clone(),
                    autostart: ui.get_autostart(),
                    shortcut: ui.get_shortcut(),
                }
            };
            let open_after = auto || ui.get_open_after();
            let weak = ui_weak.clone();
            let app = app.clone();
            std::thread::spawn(move || {
                if let Some(pid) = wait_pid {
                    install::wait_for(pid);
                }
                let progress = {
                    let weak = weak.clone();
                    move |task: usize, fraction: f32| {
                        let weak = weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak.upgrade() {
                                ui.set_task(task as i32);
                                ui.set_progress(fraction);
                            }
                        });
                    }
                };
                let outcome = if uninstalling {
                    install::uninstall(remove_data, &progress).map(|()| None)
                } else {
                    install::install(&opts, &progress).map(Some)
                };
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = weak.upgrade() else { return };
                    match outcome {
                        Ok(installed) => {
                            ui.set_progress(1.0);
                            ui.set_step(3);
                            if let Some(path) = installed {
                                if open_after {
                                    let _ = install::launch(&path, auto && minimized);
                                }
                                *app.lock().unwrap() = Some(path);
                                if auto {
                                    // The new version is starting: a moment
                                    // to read "aggiornato", then go.
                                    slint::Timer::single_shot(
                                        std::time::Duration::from_millis(1800),
                                        || {
                                            let _ = slint::quit_event_loop();
                                        },
                                    );
                                }
                            }
                        }
                        Err(e) => ui.set_error(error_text(&e).into()),
                    }
                });
            });
        }
    });

    ui.on_open_app({
        let app = app.clone();
        let ui = ui.as_weak();
        move || {
            let launched = app
                .lock()
                .unwrap()
                .as_ref()
                .map(|p| install::launch(p, false));
            if let Some(Err(e)) = launched {
                if let Some(ui) = ui.upgrade() {
                    ui.set_step(2);
                    ui.set_error(error_text(&e).into());
                }
                return;
            }
            let _ = slint::quit_event_loop();
        }
    });

    ui.on_quit(|| {
        let _ = slint::quit_event_loop();
    });

    if auto {
        ui.set_step(2);
        let weak = ui.as_weak();
        slint::Timer::single_shot(std::time::Duration::from_millis(300), move || {
            if let Some(ui) = weak.upgrade() {
                ui.invoke_start();
            }
        });
    }

    ui.run()
}

/// The folder as people read it: `~/.local/lib/trillo` on Linux.
fn shown_path(dir: &std::path::Path) -> String {
    let home = dirs::home_dir().filter(|_| cfg!(unix));
    if let Some(rest) = home.and_then(|h| dir.strip_prefix(h).ok().map(PathBuf::from)) {
        return format!("~/{}", rest.display());
    }
    dir.display().to_string()
}

fn tasks(list: Vec<&'static str>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        list.into_iter().map(SharedString::from).collect::<Vec<_>>(),
    ))
}

/// "Non riesco a scrivere …: accesso negato", first letter up.
fn error_text(e: &anyhow::Error) -> String {
    let text = format!("{e:#}");
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Qualcosa è andato storto".into(),
    }
}
