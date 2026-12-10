//! The one place that talks HTTP.
//!
//! On a computer it is `ureq`. In a browser it is a synchronous
//! `XMLHttpRequest`, which browsers allow inside a dedicated worker: the
//! engine keeps blocking there exactly as it does on its desktop thread,
//! and the page stays free.

/// What can go wrong before there is an answer to read.
#[derive(Debug)]
pub(crate) enum HttpError {
    /// The server could not be reached, or the answer broke off.
    Network(String),
    /// The answer is bigger than the caller accepts.
    TooLarge,
}

pub(crate) struct Request<'a> {
    pub method: Method,
    pub url: &'a str,
    pub headers: &'a [(&'a str, &'a str)],
    /// The bytes to send and their content type.
    pub body: Option<(&'a str, &'a [u8])>,
    /// The longest answer the caller accepts, in bytes.
    pub limit: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    Get,
    Post,
    Put,
    Delete,
}

pub(crate) struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

pub(crate) use imp::Transport;

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use std::time::Duration;

    use super::{HttpError, Method, Request, Response};

    #[derive(Clone)]
    pub(crate) struct Transport {
        agent: ureq::Agent,
    }

    impl Transport {
        pub fn new() -> Self {
            let agent = ureq::Agent::config_builder()
                .http_status_as_error(false)
                .timeout_connect(Some(Duration::from_secs(10)))
                .timeout_global(Some(Duration::from_secs(120)))
                .build()
                .into();
            Self { agent }
        }

        pub fn send(&self, req: Request<'_>) -> Result<Response, HttpError> {
            let res = match (req.method, req.body) {
                (Method::Get | Method::Delete, _) => {
                    let mut call = match req.method {
                        Method::Delete => self.agent.delete(req.url),
                        _ => self.agent.get(req.url),
                    };
                    for (name, value) in req.headers {
                        call = call.header(*name, *value);
                    }
                    call.call()
                }
                (method, body) => {
                    let mut call = match method {
                        Method::Put => self.agent.put(req.url),
                        _ => self.agent.post(req.url),
                    };
                    for (name, value) in req.headers {
                        call = call.header(*name, *value);
                    }
                    match body {
                        Some((kind, bytes)) => call.header("content-type", kind).send(bytes),
                        None => call.send_empty(),
                    }
                }
            };
            let mut res = res.map_err(|e| HttpError::Network(e.to_string()))?;
            let status = res.status().as_u16();
            let body = res
                .body_mut()
                .with_config()
                .limit(req.limit as u64)
                .read_to_vec()
                .map_err(|e| match e {
                    ureq::Error::BodyExceedsLimit(_) => HttpError::TooLarge,
                    other => HttpError::Network(other.to_string()),
                })?;
            Ok(Response { status, body })
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod imp {
    use wasm_bindgen::JsValue;
    use web_sys::{XmlHttpRequest, XmlHttpRequestResponseType};

    use super::{HttpError, Method, Request, Response};

    /// Same patience as the desktop: two minutes for a whole request.
    const TIMEOUT_MS: u32 = 120_000;

    #[derive(Clone)]
    pub(crate) struct Transport;

    impl Transport {
        pub fn new() -> Self {
            Self
        }

        pub fn send(&self, req: Request<'_>) -> Result<Response, HttpError> {
            let method = match req.method {
                Method::Get => "GET",
                Method::Post => "POST",
                Method::Put => "PUT",
                Method::Delete => "DELETE",
            };
            let xhr = XmlHttpRequest::new().map_err(network)?;
            // `false` makes the request synchronous: allowed in a worker only.
            xhr.open_with_async(method, req.url, false)
                .map_err(network)?;
            xhr.set_response_type(XmlHttpRequestResponseType::Arraybuffer);
            xhr.set_timeout(TIMEOUT_MS);
            for (name, value) in req.headers {
                xhr.set_request_header(name, value).map_err(network)?;
            }
            match req.body {
                Some((kind, bytes)) => {
                    xhr.set_request_header("content-type", kind)
                        .map_err(network)?;
                    xhr.send_with_opt_u8_array(Some(bytes))
                }
                None => xhr.send(),
            }
            .map_err(network)?;
            let status = xhr.status().map_err(network)?;
            if status == 0 {
                return Err(HttpError::Network("nessuna risposta".into()));
            }
            let answer = xhr.response().map_err(network)?;
            let body = if answer.is_null() || answer.is_undefined() {
                Vec::new()
            } else {
                let bytes = js_sys::Uint8Array::new(&answer);
                if bytes.length() as usize > req.limit {
                    return Err(HttpError::TooLarge);
                }
                bytes.to_vec()
            };
            Ok(Response { status, body })
        }
    }

    fn network(e: JsValue) -> HttpError {
        let text = js_sys::Reflect::get(&e, &JsValue::from_str("message"))
            .ok()
            .and_then(|m| m.as_string())
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "rete non disponibile".into());
        HttpError::Network(text)
    }
}
