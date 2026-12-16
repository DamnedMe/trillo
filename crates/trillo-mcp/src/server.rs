//! The HTTP side: MCP's "streamable HTTP" on 127.0.0.1 only, behind the
//! user's secret token. The Host and Origin checks stop a web page in the
//! browser from talking to it (DNS rebinding).

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::header::{AUTHORIZATION, HOST, ORIGIN};
use axum::http::{HeaderMap, Request, StatusCode};
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use subtle::ConstantTimeEq;
use tokio_util::sync::CancellationToken;

use crate::hub::Hub;
use crate::tools::TrilloTools;

/// Requests up to this size (four 8 MB pictures in base64).
const MAX_BODY: usize = 48 * 1024 * 1024;

#[derive(Debug)]
pub enum ServerError {
    /// Another program already listens there.
    PortInUse(u16),
    Other(String),
}

impl std::fmt::Display for ServerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ServerError::PortInUse(p) => {
                write!(f, "la porta {p} è già usata da un altro programma")
            }
            ServerError::Other(e) => write!(f, "server per gli agenti non avviato: {e}"),
        }
    }
}

impl std::error::Error for ServerError {}

/// The server while it runs; dropping it stops it.
pub struct Running {
    pub addr: SocketAddr,
    stop: CancellationToken,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Running {
    /// The address agents connect to.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.addr.port())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.cancel();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[derive(Clone)]
struct Auth {
    port: u16,
    token: String,
}

impl Auth {
    fn hosts(&self) -> Vec<String> {
        ["127.0.0.1", "localhost"]
            .iter()
            .map(|h| format!("{h}:{}", self.port))
            .collect()
    }

    fn origins(&self) -> Vec<String> {
        self.hosts().iter().map(|h| format!("http://{h}")).collect()
    }

    fn allows(&self, headers: &HeaderMap) -> Result<(), StatusCode> {
        let text = |name| {
            headers
                .get(name)
                .and_then(|v: &axum::http::HeaderValue| v.to_str().ok())
        };
        if !text(HOST).is_some_and(|h| self.hosts().iter().any(|a| a == h)) {
            return Err(StatusCode::FORBIDDEN);
        }
        if headers.contains_key(ORIGIN)
            && !text(ORIGIN).is_some_and(|o| self.origins().iter().any(|a| a == o))
        {
            return Err(StatusCode::FORBIDDEN);
        }
        let ok = text(AUTHORIZATION)
            .and_then(|v| v.strip_prefix("Bearer "))
            .is_some_and(|t| {
                !self.token.is_empty() && bool::from(t.as_bytes().ct_eq(self.token.as_bytes()))
            });
        if ok {
            Ok(())
        } else {
            Err(StatusCode::UNAUTHORIZED)
        }
    }
}

async fn guard(State(auth): State<Auth>, request: Request<Body>, next: Next) -> Response {
    match auth.allows(request.headers()) {
        Ok(()) => next.run(request).await,
        Err(code) => code.into_response(),
    }
}

/// Starts the server on its own thread (with its own small runtime), so
/// that the app needs no async code of its own.
pub fn start(hub: Arc<Hub>, port: u16, token: String) -> Result<Running, ServerError> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", port)).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AddrInUse {
            ServerError::PortInUse(port)
        } else {
            ServerError::Other(e.to_string())
        }
    })?;
    listener
        .set_nonblocking(true)
        .map_err(|e| ServerError::Other(e.to_string()))?;
    let addr = listener
        .local_addr()
        .map_err(|e| ServerError::Other(e.to_string()))?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("trillo-mcp")
        .enable_all()
        .build()
        .map_err(|e| ServerError::Other(e.to_string()))?;
    let auth = Auth {
        port: addr.port(),
        token,
    };
    let stop = CancellationToken::new();
    let mut config = StreamableHttpServerConfig::default()
        .with_allowed_hosts(auth.hosts())
        .with_allowed_origins(auth.origins());
    config.cancellation_token = stop.child_token();
    config.max_request_body_bytes = MAX_BODY;
    let service: StreamableHttpService<TrilloTools, LocalSessionManager> =
        StreamableHttpService::new(
            move || Ok(TrilloTools::new(Arc::clone(&hub))),
            Default::default(),
            config,
        );
    let router = Router::new()
        .nest_service("/mcp", service)
        .layer(from_fn_with_state(auth, guard));
    let stopped = stop.clone();
    let thread = std::thread::Builder::new()
        .name("trillo-mcp".into())
        .spawn(move || {
            runtime.block_on(async move {
                let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
                    return;
                };
                let _ = axum::serve(listener, router)
                    .with_graceful_shutdown(async move { stopped.cancelled_owned().await })
                    .await;
            });
            runtime.shutdown_timeout(std::time::Duration::from_secs(1));
        })
        .map_err(|e| ServerError::Other(e.to_string()))?;
    Ok(Running {
        addr,
        stop,
        thread: Some(thread),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn auth() -> Auth {
        Auth {
            port: 47615,
            token: "segreto".into(),
        }
    }

    fn headers(pairs: &[(axum::http::HeaderName, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(k.clone(), HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn only_this_computer_with_the_token_gets_in() {
        let ok = [(HOST, "127.0.0.1:47615"), (AUTHORIZATION, "Bearer segreto")];
        assert_eq!(auth().allows(&headers(&ok)), Ok(()));
        let local = [
            (HOST, "localhost:47615"),
            (AUTHORIZATION, "Bearer segreto"),
            (ORIGIN, "http://localhost:47615"),
        ];
        assert_eq!(auth().allows(&headers(&local)), Ok(()));
        for bad in [
            vec![
                (HOST, "evil.example:47615"),
                (AUTHORIZATION, "Bearer segreto"),
            ],
            vec![
                (HOST, "127.0.0.1:47615"),
                (AUTHORIZATION, "Bearer segreto"),
                (ORIGIN, "https://evil.example"),
            ],
        ] {
            assert_eq!(auth().allows(&headers(&bad)), Err(StatusCode::FORBIDDEN));
        }
        for token in [
            "Bearer segret",
            "Bearer segretoo",
            "segreto",
            "bearer segreto",
        ] {
            let h = [(HOST, "127.0.0.1:47615"), (AUTHORIZATION, token)];
            assert_eq!(
                auth().allows(&headers(&h)),
                Err(StatusCode::UNAUTHORIZED),
                "{token}"
            );
        }
        let empty = Auth {
            port: 1,
            token: String::new(),
        };
        assert_eq!(
            empty.allows(&headers(&[
                (HOST, "127.0.0.1:1"),
                (AUTHORIZATION, "Bearer ")
            ])),
            Err(StatusCode::UNAUTHORIZED)
        );
    }
}
