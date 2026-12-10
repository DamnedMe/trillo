//! The live connection: the server pushes a note on a WebSocket whenever
//! there is something new, and the client then syncs.
//!
//! The socket only says "something happened"; the events themselves are
//! always read through [`crate::client::Client::sync`], so nothing is lost
//! while the connection is down.

use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use tungstenite::client::IntoClientRequest;
use tungstenite::http::HeaderValue;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

/// How often to ping, so that proxies keep the connection open.
const PING_EVERY: Duration = Duration::from_secs(30);
/// Wait before reconnecting, doubled after each failure up to the maximum.
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(60);

/// What the live connection reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// Connected (or reconnected): sync now, events may have been missed.
    Connected,
    /// The server pushed something new.
    Activity,
    /// The connection dropped; it will retry by itself.
    Disconnected,
}

/// A running live connection. Dropping it closes the connection.
pub struct Live {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Live {
    /// Connects to `url` (a `ws://` or `wss://` address) with the device
    /// token and calls `on_signal` from a background thread.
    pub fn start(url: String, token: String, on_signal: impl Fn(Signal) + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::Builder::new()
            .name("trillo-live".into())
            .spawn(move || run(&url, &token, &flag, &on_signal))
            .expect("the live thread starts");
        Self {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(url: &str, token: &str, stop: &AtomicBool, on_signal: &dyn Fn(Signal)) {
    let mut wait = RETRY_FIRST;
    while !stop.load(Ordering::Relaxed) {
        match connect(url, token) {
            Ok(mut socket) => {
                wait = RETRY_FIRST;
                on_signal(Signal::Connected);
                listen(&mut socket, stop, on_signal);
                let _ = socket.close(None);
                on_signal(Signal::Disconnected);
            }
            Err(e) => tracing::debug!("connessione live non riuscita: {e}"),
        }
        sleep_unless_stopped(wait, stop);
        wait = (wait * 2).min(RETRY_MAX);
    }
}

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

fn connect(url: &str, token: &str) -> Result<Socket, String> {
    let mut request = url.into_client_request().map_err(|e| e.to_string())?;
    let auth = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|e| e.to_string())?;
    request.headers_mut().insert("authorization", auth);
    let (socket, _) = tungstenite::connect(request).map_err(|e| e.to_string())?;
    // Short reads let the loop ping and notice `stop`.
    let tcp = match socket.get_ref() {
        MaybeTlsStream::Plain(s) => s,
        MaybeTlsStream::Rustls(s) => s.get_ref(),
        _ => return Ok(socket),
    };
    tcp.set_read_timeout(Some(Duration::from_millis(500)))
        .map_err(|e| e.to_string())?;
    Ok(socket)
}

fn listen(socket: &mut Socket, stop: &AtomicBool, on_signal: &dyn Fn(Signal)) {
    let mut since_ping = Duration::ZERO;
    let tick = Duration::from_millis(500);
    while !stop.load(Ordering::Relaxed) {
        match socket.read() {
            Ok(Message::Text(text)) if text.as_str() == "pong" => {}
            Ok(Message::Text(_)) | Ok(Message::Binary(_)) => on_signal(Signal::Activity),
            Ok(Message::Close(_)) => return,
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                since_ping += tick;
                if since_ping >= PING_EVERY {
                    since_ping = Duration::ZERO;
                    if socket.send(Message::text("ping")).is_err() {
                        return;
                    }
                }
            }
            Err(_) => return,
        }
    }
}

fn sleep_unless_stopped(total: Duration, stop: &AtomicBool) {
    let step = Duration::from_millis(100);
    let mut slept = Duration::ZERO;
    while slept < total && !stop.load(Ordering::Relaxed) {
        std::thread::sleep(step);
        slept += step;
    }
}
