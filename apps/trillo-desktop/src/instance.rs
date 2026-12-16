//! One Trillo at a time. Trillo now stays running when its window is
//! closed, so starting it again (Start menu, desktop icon) must not open a
//! second copy on the same chats and keys: the new one asks the running one
//! to show its window, then exits.
//!
//! The running copy holds a lock on a file in its data folder (released by
//! the system when it exits, even after a crash) and listens on a loopback
//! port written next to it. The listening thread sleeps in `accept` and
//! costs nothing until it is called.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What the second copy says.
const OPEN: &str = "trillo-apri";

/// Held for the life of the process by the copy that runs.
pub struct Instance {
    _lock: Option<std::fs::File>,
}

pub enum Claim {
    /// This is the only Trillo: go on.
    First(Instance),
    /// Another Trillo runs and was asked to show its window.
    Woken,
    /// Another Trillo runs but did not answer.
    Busy,
}

fn lock_path(dir: &Path) -> PathBuf {
    dir.join("trillo.lock")
}

fn port_path(dir: &Path) -> PathBuf {
    dir.join("trillo.porta")
}

/// Claims `dir` (the data folder) for this process. `on_open` runs on a
/// background thread each time another copy asks for the window.
pub fn claim(dir: &Path, on_open: impl Fn() + Send + 'static) -> Claim {
    let _ = std::fs::create_dir_all(dir);
    let file = match std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path(dir))
    {
        Ok(f) => f,
        // Nothing to lock with: behave as before (one copy per start).
        Err(e) => {
            tracing::warn!("blocco dell'istanza non creato: {e}");
            return Claim::First(Instance { _lock: None });
        }
    };
    match file.try_lock() {
        Ok(()) => {
            listen(dir, on_open);
            Claim::First(Instance { _lock: Some(file) })
        }
        Err(std::fs::TryLockError::WouldBlock) => wake(dir),
        Err(std::fs::TryLockError::Error(e)) => {
            tracing::warn!("blocco dell'istanza non riuscito: {e}");
            Claim::First(Instance { _lock: Some(file) })
        }
    }
}

fn listen(dir: &Path, on_open: impl Fn() + Send + 'static) {
    let listener = match TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))) {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!("porta dell'istanza non aperta: {e}");
            return;
        }
    };
    let Ok(addr) = listener.local_addr() else {
        return;
    };
    if let Err(e) = std::fs::write(port_path(dir), addr.port().to_string()) {
        tracing::warn!("porta dell'istanza non salvata: {e}");
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("trillo-istanza".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut line = String::new();
                let mut reader = BufReader::new(&stream);
                if reader.read_line(&mut line).is_ok() && line.trim() == OPEN {
                    on_open();
                    let _ = (&stream).write_all(b"ok\n");
                }
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("istanza: {e}");
    }
}

/// Asks the running copy for its window. It may be starting right now and
/// not listen yet: a few tries over about three seconds.
fn wake(dir: &Path) -> Claim {
    // Started by a click, this copy may bring a window to the front: it
    // lets the running one do it (Windows refuses otherwise).
    #[cfg(windows)]
    // SAFETY: a plain call, ASFW_ANY.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(u32::MAX);
    }
    for _ in 0..15 {
        if ask(dir).is_some() {
            return Claim::Woken;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Claim::Busy
}

fn ask(dir: &Path) -> Option<()> {
    let port: u16 = std::fs::read_to_string(port_path(dir))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(500)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream.write_all(format!("{OPEN}\n").as_bytes()).ok()?;
    let mut answer = String::new();
    BufReader::new(&stream).read_line(&mut answer).ok()?;
    (answer.trim() == "ok").then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn a_second_copy_wakes_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let opened = Arc::new(AtomicUsize::new(0));
        let counter = opened.clone();
        let first = claim(dir.path(), move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        assert!(matches!(first, Claim::First(_)));
        let second = claim(dir.path(), || panic!("the second copy never listens"));
        assert!(matches!(second, Claim::Woken));
        assert_eq!(opened.load(Ordering::SeqCst), 1);
        // Once the first is gone, the next start runs normally.
        drop(first);
        assert!(matches!(claim(dir.path(), || {}), Claim::First(_)));
    }
}
