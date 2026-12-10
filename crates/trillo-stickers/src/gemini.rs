//! The two calls to the Gemini API: the image models a key can use, and one
//! picture.
//!
//! From Google's documentation (read in December 2026):
//! - `GET /v1beta/models` lists the models of a key;
//! - `POST /v1beta/interactions` with `response_format: {"type": "image"}`
//!   answers with `steps`; a step of type `model_output` holds content
//!   blocks, and an image block carries the picture as base64 in `data`
//!   (a step of type `thought` may hold drafts, which are not the answer);
//! - `store: false` keeps the exchange off Google's servers, where it
//!   would otherwise stay for up to 55 days;
//! - `generation_config: {"thinking_level": "minimal"}` asks for the least
//!   thinking before drawing (it cannot be turned off, and it is billed):
//!   a sticker needs no more, and comes sooner and cheaper.
//!
//! The key travels in the `x-goog-api-key` header, to Google only.

use std::time::Duration;

use base64::Engine;
use serde_json::{Value, json};

const BASE: &str = "https://generativelanguage.googleapis.com/v1beta";
/// Used unless the person picks another: Nano Banana 2.1, the model Google
/// recommends since October 2026, at about three cents a picture. The one
/// before it (`gemini-3.1-flash-image`) costs twice as much and is on its
/// way out.
pub const DEFAULT_MODEL: &str = "gemini-nano-banana-2.1";
/// A 1024 pixel PNG in base64 is a few megabytes.
const MAX_ANSWER: u64 = 48 * 1024 * 1024;

/// Why a sticker could not be made, in words for the person (Google's own
/// message, when there is one, follows in brackets).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error(
        "Google non accetta la chiave: controlla di averla copiata tutta e che non sia bloccata{}",
        detail(.0)
    )]
    Key(String),
    #[error(
        "la chiave non ha la fatturazione attiva, o il credito è finito: \
         le immagini non sono nel piano gratuito di Google{}",
        detail(.0)
    )]
    Billing(String),
    #[error(
        "Google ha raggiunto il limite di richieste della tua chiave: riprova tra un minuto{}",
        detail(.0)
    )]
    Busy(String),
    #[error(
        "il modello «{id}» non è disponibile per questa chiave: scegline un altro{}",
        detail(.message)
    )]
    Model { id: String, message: String },
    #[error("Google non ha disegnato l'adesivo: prova a descriverlo in un altro modo{}", detail(.0))]
    Refused(String),
    #[error("Google non è raggiungibile: {0}")]
    Network(String),
    #[error("Google ha risposto con un errore {status}{}", detail(.message))]
    Server { status: u16, message: String },
    #[error("immagine non leggibile: {0}")]
    Image(String),
}

fn detail(text: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!(" ({text})")
    }
}

/// An image model the key can use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    /// What goes in the request, such as `gemini-nano-banana-2.1`.
    pub id: String,
    /// Google's name for it, such as "Nano Banana 2.1".
    pub name: String,
}

/// The Gemini API with one person's key.
pub struct Gemini {
    agent: ureq::Agent,
    base: String,
    key: String,
}

impl Gemini {
    pub fn new(key: &str) -> Self {
        Self::at(BASE, key)
    }

    /// Another address instead of Google's (the tests' stand-in).
    pub fn at(base: &str, key: &str) -> Self {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(15)))
            // A picture takes ten to thirty seconds.
            .timeout_global(Some(Duration::from_secs(150)))
            .build()
            .into();
        Self {
            agent,
            base: base.trim_end_matches('/').to_string(),
            key: key.trim().to_string(),
        }
    }

    /// Checks the key and lists the image models it can use, the one to
    /// prefer first. Free: nothing is generated.
    pub fn image_models(&self) -> Result<Vec<Model>, Error> {
        let mut models = vec![];
        let mut page = String::new();
        // A key sees a few dozen models; ten pages are far more than enough.
        for _ in 0..10 {
            let url = format!("{}/models?pageSize=200{page}", self.base);
            let answer = read(
                self.agent
                    .get(&url)
                    .header("x-goog-api-key", &self.key)
                    .call(),
                "",
            )?;
            models.extend(models_in(&answer));
            match answer.get("nextPageToken").and_then(Value::as_str) {
                Some(token) if !token.is_empty() => page = format!("&pageToken={}", escape(token)),
                _ => break,
            }
        }
        models.sort_by(|a, b| (rank(&a.id), &b.id).cmp(&(rank(&b.id), &a.id)));
        models.dedup();
        Ok(models)
    }

    /// One picture for this prompt, as Google sent it (PNG or JPEG).
    pub fn image(&self, model: &str, prompt: &str) -> Result<Vec<u8>, Error> {
        let url = format!("{}/interactions", self.base);
        let ask = |asked: Asked| {
            read_or_status(
                self.agent
                    .post(&url)
                    .header("x-goog-api-key", &self.key)
                    .send_json(request(model, prompt, asked)),
                model,
            )
        };
        let mut answer = ask(Asked::Everything);
        for less in [Asked::Square, Asked::Nothing] {
            // "… is not supported for this model", "unknown field …": a
            // setting this model does not take, so once more with less (a
            // refused request is not charged). A wrong key or no credit are
            // told apart, and asking again would not change them.
            match &answer {
                Err((400, Error::Server { .. } | Error::Model { .. })) => answer = ask(less),
                _ => break,
            }
        }
        image_in(&answer.map_err(|(_, error)| error)?)
    }

    /// The whole way: the picture of `subject` in a style, cut out and
    /// shrunk to a sticker (PNG with a transparent background).
    pub fn sticker(
        &self,
        model: &str,
        subject: &str,
        style: crate::Style,
    ) -> Result<Vec<u8>, Error> {
        let picture = self.image(model, &crate::prompt(subject, style))?;
        crate::cutout::sticker_png(&picture)
    }
}

/// What a request asks beyond the picture itself. Not every model takes
/// every setting, so a refused request is tried again with less.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Asked {
    Nothing,
    /// A square picture, in the answer itself.
    Square,
    /// And little thinking before drawing.
    Everything,
}

fn request(model: &str, prompt: &str, asked: Asked) -> Value {
    let mut body = json!({
        "model": model,
        "input": prompt,
        // Nothing to come back to: Google need not keep the exchange.
        "store": false,
    });
    if asked >= Asked::Square {
        body["response_format"] = json!({
            "type": "image",
            "aspect_ratio": "1:1",
            // In the answer itself, not at an address to fetch afterwards.
            "delivery": "inline",
        });
    }
    if asked >= Asked::Everything {
        body["generation_config"] = json!({ "thinking_level": "minimal" });
    }
    body
}

fn read(
    res: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    model: &str,
) -> Result<Value, Error> {
    read_or_status(res, model).map_err(|(_, error)| error)
}

/// Google's answer, or what went wrong with the HTTP status it came with
/// (0 when no answer came at all).
fn read_or_status(
    res: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    model: &str,
) -> Result<Value, (u16, Error)> {
    let mut res = res.map_err(|e| (0, Error::Network(e.to_string())))?;
    let status = res.status().as_u16();
    let text = res
        .body_mut()
        .with_config()
        .limit(MAX_ANSWER)
        .read_to_string()
        .map_err(|e| (0, Error::Network(e.to_string())))?;
    if !(200..300).contains(&status) {
        return Err((status, error_from(status, &text, model)));
    }
    let unreadable = |e: serde_json::Error| Error::Server {
        status,
        message: format!("risposta non leggibile: {e}"),
    };
    serde_json::from_str(&text).map_err(|e| (status, unreadable(e)))
}

/// Google's error answers, sorted into what the person can do about them.
fn error_from(status: u16, body: &str, model: &str) -> Error {
    let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let message = [
        &parsed["error"]["message"],
        &parsed["errors"][0]["message"],
        &parsed["message"],
    ]
    .into_iter()
    .find_map(Value::as_str)
    .unwrap_or(body);
    let message = short(message, 240);
    // The reason codes are in the details, so look at the whole answer.
    let all = body.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| all.contains(w));
    if status == 401 || has(&["api_key_invalid", "api key not valid", "api key expired"]) {
        Error::Key(message)
    } else if status == 402
        || has(&[
            "free_tier",
            "free tier",
            "limit: 0",
            "billing account",
            "enable billing",
            "billing is not enabled",
            "billing has not been enabled",
            "prepay",
            "credit balance",
        ])
    {
        Error::Billing(message)
    } else if status == 403 {
        Error::Key(message)
    } else if status == 429 {
        Error::Busy(message)
    } else if status == 404
        || (status == 400
            && all.contains("model")
            && has(&[
                "not found",
                "not supported",
                "unknown model",
                "does not exist",
            ]))
    {
        Error::Model {
            id: model.to_string(),
            message,
        }
    } else {
        Error::Server { status, message }
    }
}

/// The picture in an answer. The final output counts, not the drafts a
/// model may show while thinking; with several pictures, the last one.
fn image_in(answer: &Value) -> Result<Vec<u8>, Error> {
    let mut found = Found::default();
    for step in outputs(answer) {
        collect(step, &mut found);
    }
    if found.data.is_empty() {
        // Not the shape the documentation describes: look everywhere.
        collect(answer, &mut found);
    }
    let Some(data) = found.data.last() else {
        return Err(if found.elsewhere {
            Error::Image("Google ha mandato un indirizzo al posto dell'immagine".into())
        } else {
            Error::Refused(reason_in(answer))
        });
    };
    let data: String = data.chars().filter(|c| !c.is_whitespace()).collect();
    let padding = base64::engine::GeneralPurposeConfig::new()
        .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent);
    base64::engine::GeneralPurpose::new(&base64::alphabet::STANDARD, padding)
        .decode(data)
        .map_err(|e| Error::Image(e.to_string()))
}

fn outputs(answer: &Value) -> impl Iterator<Item = &Value> {
    answer["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|step| step["type"] == "model_output")
}

/// The pictures of an answer, in base64.
#[derive(Default)]
struct Found<'a> {
    data: Vec<&'a str>,
    /// A picture was only named by its address (`uri`), not sent.
    elsewhere: bool,
}

fn collect<'a>(value: &'a Value, found: &mut Found<'a>) {
    match value {
        Value::Object(map) => {
            let kind = map.get("type").and_then(Value::as_str);
            if kind == Some("thought") {
                // Drafts on the way to the answer.
                return;
            }
            if kind == Some("image") {
                match map.get("data").and_then(Value::as_str) {
                    Some(data) if !data.is_empty() => found.data.push(data),
                    _ => found.elsewhere |= map.get("uri").is_some_and(Value::is_string),
                }
                return;
            }
            // The shape of the older generateContent call.
            for key in ["inlineData", "inline_data"] {
                if let Some(data) = map.get(key).and_then(|i| i["data"].as_str()) {
                    found.data.push(data);
                }
            }
            // Not what was sent, should the answer repeat it.
            for (_, child) in map.iter().filter(|(key, _)| *key != "input") {
                collect(child, found);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| collect(item, found)),
        _ => {}
    }
}

/// What came instead of a picture: the model's words, or how it ended.
fn reason_in(answer: &Value) -> String {
    let said: Vec<&str> = outputs(answer)
        .flat_map(|step| step["content"].as_array().into_iter().flatten())
        .filter_map(|block| block["text"].as_str())
        .collect();
    if !said.is_empty() {
        return short(&said.join(" "), 200);
    }
    if let Some(message) = answer["errors"][0]["message"].as_str() {
        return short(message, 200);
    }
    match answer["status"].as_str() {
        Some(status) if status != "completed" => status.to_string(),
        _ => String::new(),
    }
}

fn models_in(answer: &Value) -> Vec<Model> {
    answer["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m["name"].as_str()?.trim_start_matches("models/");
            is_image_model(id).then(|| Model {
                id: id.to_string(),
                name: m["displayName"].as_str().unwrap_or(id).to_string(),
            })
        })
        .collect()
}

/// The Nano Banana family. Imagen is another API, with other requests.
fn is_image_model(id: &str) -> bool {
    let id = id.to_lowercase();
    (id.contains("image") || id.contains("banana"))
        && !id.starts_with("imagen")
        && !id.contains("embedding")
}

/// Which model to offer first: the one Google recommends ("Nano Banana"
/// by name since 2.1), then the quick "lite", then the older ones, the
/// costly "pro" and what is still being tried out last. Within a group the
/// newer comes first.
fn rank(id: &str) -> u8 {
    let id = id.to_lowercase();
    if id.contains("preview") || id.contains("exp") {
        4
    } else if id.contains("pro") {
        3
    } else if id.contains("banana") {
        0
    } else if id.contains("lite") {
        1
    } else {
        2
    }
}

fn short(text: &str, limit: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match text.char_indices().nth(limit) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

/// For a query string.
fn escape(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    use super::*;

    /// A stand-in for Google: answers each request in turn with the next
    /// `(status, body)` and reports what it was asked.
    fn stand_in(answers: Vec<(u16, String)>) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1beta", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for (status, body) in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                loop {
                    let n = stream.read(&mut buf).unwrap();
                    request.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&request);
                    let Some(head) = text.find("\r\n\r\n") else {
                        continue;
                    };
                    let length = text[..head]
                        .lines()
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("content-length:")
                                .map(str::trim)
                                .and_then(|v| v.parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    if n == 0 || request.len() >= head + 4 + length {
                        break;
                    }
                }
                tx.send(String::from_utf8_lossy(&request).into_owned())
                    .unwrap();
                let reply = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });
        (base, rx)
    }

    fn b64(bytes: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    #[test]
    fn a_picture_is_asked_and_read() {
        let picture = b"not really a png, but long enough to stand for one".to_vec();
        let answer = json!({
            "id": "int_1", "status": "completed",
            "steps": [
                { "type": "thought", "summary": [{ "type": "image", "data": b64(b"a draft") }] },
                { "type": "model_output", "content": [
                    { "type": "text", "text": "Ecco." },
                    { "type": "image", "mime_type": "image/png", "data": b64(&picture) },
                ]},
            ],
        });
        let (base, asked) = stand_in(vec![(200, answer.to_string())]);
        let got = Gemini::at(&base, " la-mia-chiave ").image("gemini-x-image", "un gatto");
        assert_eq!(got, Ok(picture));

        let request = asked.recv().unwrap();
        assert!(
            request.starts_with("POST /v1beta/interactions HTTP/1.1"),
            "{request}"
        );
        assert!(
            request
                .to_lowercase()
                .contains("x-goog-api-key: la-mia-chiave\r\n")
        );
        let body: Value = serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["model"], "gemini-x-image");
        assert_eq!(body["input"], "un gatto");
        assert_eq!(body["store"], false);
        assert_eq!(
            body["response_format"],
            json!({ "type": "image", "aspect_ratio": "1:1", "delivery": "inline" })
        );
        assert_eq!(
            body["generation_config"],
            json!({ "thinking_level": "minimal" })
        );
    }

    #[test]
    fn a_refused_setting_is_asked_again_without_it() {
        let refused = |what: &str| {
            let body = json!({ "error": { "code": 400, "status": "INVALID_ARGUMENT",
                "message": format!("Unknown field {what}") } });
            (400, body.to_string())
        };
        let answer = |picture: &[u8]| {
            let body = json!({ "steps": [{ "type": "model_output",
                "content": [{ "type": "image", "data": b64(picture) }] }] });
            (200, body.to_string())
        };
        // The model does not take a thinking level: the square picture stays.
        // Google's words name the model, yet the model is not what is wrong.
        let unsupported = json!({ "error": { "code": 400, "status": "INVALID_ARGUMENT",
            "message": "Thinking level is not supported for this model." } });
        let (base, asked) = stand_in(vec![(400, unsupported.to_string()), answer(b"second")]);
        let got = Gemini::at(&base, "k").image("m-image", "p");
        assert_eq!(got, Ok(b"second".to_vec()));
        let first = asked.recv().unwrap();
        assert!(first.contains("thinking_level") && first.contains("response_format"));
        let second = asked.recv().unwrap();
        assert!(!second.contains("generation_config") && second.contains("aspect_ratio"));

        // Nor a format: the bare request.
        let (base, asked) = stand_in(vec![
            refused("thinking_level"),
            refused("response_format.aspect_ratio"),
            answer(b"third time lucky"),
        ]);
        let got = Gemini::at(&base, "k").image("m-image", "p");
        assert_eq!(got, Ok(b"third time lucky".to_vec()));
        let last = asked.iter().take(3).last().unwrap();
        let body: Value = serde_json::from_str(last.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(
            body,
            json!({ "model": "m-image", "input": "p", "store": false })
        );

        // What is wrong with the request itself is said, after three tries.
        let (base, asked) = stand_in(vec![refused("a"), refused("b"), refused("input")]);
        let got = Gemini::at(&base, "k").image("m-image", "p");
        assert_eq!(
            got,
            Err(Error::Server {
                status: 400,
                message: "Unknown field input".into()
            })
        );
        assert_eq!(asked.iter().take(3).count(), 3);

        // And a model that cannot draw at all is a model to change.
        let cannot = json!({ "error": { "code": 400, "status": "INVALID_ARGUMENT",
            "message": "Image output is not supported for this model." } });
        let (base, _asked) = stand_in(vec![(400, cannot.to_string()); 3]);
        let got = Gemini::at(&base, "k").image("m-image", "p").unwrap_err();
        assert!(
            matches!(&got, Error::Model { id, .. } if id == "m-image"),
            "{got:?}"
        );
        let shown = got.to_string();
        assert!(
            shown.ends_with("(Image output is not supported for this model.)"),
            "{shown}"
        );
    }

    #[test]
    fn what_no_setting_can_fix_is_not_asked_twice() {
        let wrong = json!({ "error": { "code": 400, "status": "INVALID_ARGUMENT",
            "message": "API key not valid. Please pass a valid API key.",
            "details": [{ "reason": "API_KEY_INVALID" }] } });
        // One answer only: a second request would find nobody and fail as
        // "no network".
        let (base, _asked) = stand_in(vec![(400, wrong.to_string())]);
        let got = Gemini::at(&base, "k").image("m-image", "p");
        assert!(matches!(got, Err(Error::Key(_))), "{got:?}");
    }

    #[test]
    fn other_shapes_of_answer_are_understood() {
        // Without steps, and the shape of the older generateContent call.
        let flat = json!({ "outputs": [{ "type": "image", "data": b64(b"flat") }] });
        assert_eq!(image_in(&flat), Ok(b"flat".to_vec()));
        let old = json!({ "candidates": [{ "content": { "parts": [
            { "text": "ok" }, { "inlineData": { "mimeType": "image/png", "data": b64(b"old") } } ]}}]});
        assert_eq!(image_in(&old), Ok(b"old".to_vec()));
        // Unpadded base64, broken over lines.
        let loose = json!({ "steps": [{ "type": "model_output",
            "content": [{ "type": "image", "data": "aGVsbG8gd29y\nbGQ" }] }] });
        assert_eq!(image_in(&loose), Ok(b"hello world".to_vec()));
    }

    #[test]
    fn a_draft_is_never_taken_for_the_picture() {
        // The model thought, drew a draft and then answered with words only.
        let draft = json!({ "status": "completed", "steps": [
            { "type": "thought", "signature": "s",
              "summary": [{ "type": "image", "data": b64(b"a draft") }] },
            { "type": "model_output", "content": [{ "type": "text", "text": "No." }] },
        ]});
        assert_eq!(image_in(&draft), Err(Error::Refused("No.".into())));
        // The same in a shape nobody documented.
        let odd = json!({ "result": [
            { "type": "thought", "summary": [{ "type": "image", "data": b64(b"a draft") }] },
            { "type": "image", "data": b64(b"the picture") },
        ]});
        assert_eq!(image_in(&odd), Ok(b"the picture".to_vec()));
    }

    #[test]
    fn a_picture_left_at_an_address_is_said_so() {
        let linked = json!({ "status": "completed", "steps": [{ "type": "model_output",
            "content": [{ "type": "image", "mime_type": "image/jpeg",
                "uri": "https://generativelanguage.googleapis.com/v1beta/files/abc" }] }] });
        let error = image_in(&linked).unwrap_err();
        assert_eq!(
            error.to_string(),
            "immagine non leggibile: Google ha mandato un indirizzo al posto dell'immagine"
        );
    }

    #[test]
    fn no_picture_says_why() {
        let words = json!({ "status": "completed", "steps": [{ "type": "model_output",
            "content": [{ "type": "text", "text": "I can't create that image." }] }] });
        assert_eq!(
            image_in(&words),
            Err(Error::Refused("I can't create that image.".into()))
        );
        let failed = json!({ "status": "failed", "steps": [] });
        assert_eq!(image_in(&failed), Err(Error::Refused("failed".into())));
        let shown = image_in(&failed).unwrap_err().to_string();
        assert!(
            shown.starts_with("Google non ha disegnato l'adesivo"),
            "{shown}"
        );
        assert!(shown.ends_with("(failed)"), "{shown}");
    }

    #[test]
    fn errors_say_what_to_do() {
        let google = |code: u16, status: &str, message: &str, reason: &str| {
            json!({ "error": { "code": code, "status": status, "message": message,
                "details": [{ "reason": reason }] } })
            .to_string()
        };
        let key = error_from(
            400,
            &google(
                400,
                "INVALID_ARGUMENT",
                "API key not valid. Please pass a valid API key.",
                "API_KEY_INVALID",
            ),
            "m",
        );
        assert!(matches!(key, Error::Key(_)), "{key:?}");
        assert!(matches!(
            error_from(403, &google(403, "PERMISSION_DENIED", "Blocked", ""), "m"),
            Error::Key(_)
        ));
        let free = error_from(
            429,
            &google(
                429,
                "RESOURCE_EXHAUSTED",
                "Quota exceeded for metric: generate_content_free_tier_requests, limit: 0",
                "",
            ),
            "m",
        );
        assert!(matches!(free, Error::Billing(_)), "{free:?}");
        assert!(matches!(error_from(402, "", "m"), Error::Billing(_)));
        let busy = error_from(
            429,
            &google(
                429,
                "RESOURCE_EXHAUSTED",
                "Resource has been exhausted (e.g. check quota).",
                "RATE_LIMIT_EXCEEDED",
            ),
            "m",
        );
        assert!(matches!(busy, Error::Busy(_)), "{busy:?}");
        let gone = error_from(
            404,
            &google(404, "NOT_FOUND", "models/m is not found", ""),
            "m",
        );
        assert!(
            matches!(&gone, Error::Model { id, .. } if id == "m"),
            "{gone:?}"
        );
        assert_eq!(
            gone.to_string(),
            "il modello «m» non è disponibile per questa chiave: scegline un altro \
             (models/m is not found)"
        );
        let unknown = error_from(
            400,
            &google(400, "INVALID_ARGUMENT", "Model m does not exist", ""),
            "m",
        );
        assert!(
            matches!(&unknown, Error::Model { id, .. } if id == "m"),
            "{unknown:?}"
        );
        let odd = error_from(503, "<html>Service Unavailable</html>", "m");
        assert_eq!(
            odd,
            Error::Server {
                status: 503,
                message: "<html>Service Unavailable</html>".into()
            }
        );
        assert_eq!(
            odd.to_string(),
            "Google ha risposto con un errore 503 (<html>Service Unavailable</html>)"
        );
    }

    #[test]
    fn the_models_of_a_key_recommended_first() {
        let first = json!({ "nextPageToken": "a/b=", "models": [
            { "name": "models/gemini-3-pro-image", "displayName": "Nano Banana Pro" },
            { "name": "models/gemini-3.1-flash", "displayName": "Gemini 3.1 Flash" },
            { "name": "models/imagen-4.0-generate-001", "displayName": "Imagen 4" },
            { "name": "models/gemini-2.5-flash-image", "displayName": "Nano Banana" },
        ]});
        let second = json!({ "models": [
            { "name": "models/gemini-3.1-flash-image", "displayName": "Nano Banana 2" },
            { "name": "models/gemini-nano-banana-2.1" },
            { "name": "models/gemini-3.1-flash-lite-image", "displayName": "Nano Banana 2 Lite" },
            { "name": "models/gemini-embedding-image-001", "displayName": "Embedding" },
            { "name": "models/gemini-nano-banana-3-preview", "displayName": "Nano Banana 3 (prova)" },
        ]});
        let (base, asked) = stand_in(vec![(200, first.to_string()), (200, second.to_string())]);
        let models = Gemini::at(&base, "k").image_models().unwrap();
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "gemini-nano-banana-2.1",
                "gemini-3.1-flash-lite-image",
                "gemini-3.1-flash-image",
                "gemini-2.5-flash-image",
                "gemini-3-pro-image",
                "gemini-nano-banana-3-preview",
            ]
        );
        assert_eq!(models[0].id, DEFAULT_MODEL);
        // Without Google's name for it, its id.
        assert_eq!(models[0].name, "gemini-nano-banana-2.1");
        assert_eq!(models[1].name, "Nano Banana 2 Lite");
        assert!(
            asked
                .recv()
                .unwrap()
                .starts_with("GET /v1beta/models?pageSize=200 HTTP/1.1")
        );
        assert!(
            asked
                .recv()
                .unwrap()
                .starts_with("GET /v1beta/models?pageSize=200&pageToken=a%2Fb%3D HTTP/1.1")
        );
    }

    #[test]
    fn a_wrong_key_is_told_apart_from_no_network() {
        let wrong = json!({ "error": { "code": 400, "message": "API key not valid." } });
        let (base, _asked) = stand_in(vec![(400, wrong.to_string())]);
        assert!(matches!(
            Gemini::at(&base, "k").image_models(),
            Err(Error::Key(_))
        ));
        // Nobody listens here.
        let gone = Gemini::at("http://127.0.0.1:9/v1beta", "k").image_models();
        assert!(matches!(gone, Err(Error::Network(_))), "{gone:?}");
    }
}
