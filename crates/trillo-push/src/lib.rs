//! Web Push, the part that needs no network.
//!
//! A phone that has Trillo closed is reached through its browser's push
//! service (Apple's, Google's, Mozilla's). The server hands that service a
//! notification sealed for the one browser that asked for it, so the push
//! service carries it without reading it, and proves who is sending with a
//! short-lived signed pass.
//!
//! - [`seal`]: the sealed message, RFC 8291 over RFC 8188 (`aes128gcm`).
//! - [`VapidKey`]: the server's identity towards push services, RFC 8292.
//! - [`audience`]: which push services Trillo talks to at all.
//! - [`Notification`]: what the phone is told. Never the text of a message:
//!   the server cannot read it.
//!
//! The caller brings the random bytes and the time, as in `trillo-tokens`.

use aes_gcm::{
    Aes128Gcm, Nonce,
    aead::{Aead, KeyInit},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use hkdf::Hkdf;
use p256::{
    PublicKey, SecretKey,
    ecdh::diffie_hellman,
    ecdsa::{Signature, SigningKey, signature::Signer},
    elliptic_curve::sec1::ToEncodedPoint,
};
use serde::Serialize;
use sha2::Sha256;

/// The longest sealed message a push service must take (RFC 8030 asks for
/// 4096 bytes; Apple says 4 KB).
pub const MAX_BODY: usize = 4096;
/// Record size written in the header: the whole message is one record.
const RECORD_SIZE: u32 = 4096;
/// Header (salt, record size, key length, key) and the cipher's tag.
const OVERHEAD: usize = 16 + 4 + 1 + 65 + 16;
/// How long a pass is good for. Apple refuses more than a day, and asks
/// not to make a new one more than once an hour: the caller keeps it.
pub const PASS_SECONDS: u64 = 12 * 60 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PushError {
    /// The browser's key is not a point of the P-256 curve.
    #[error("chiave del browser non valida")]
    BrowserKey,
    /// The browser's secret is not 16 bytes.
    #[error("segreto del browser non valido")]
    BrowserSecret,
    /// The random bytes handed in cannot be a private key (practically never).
    #[error("numeri casuali non adatti")]
    Random,
    #[error("notifica troppo lunga")]
    TooLong,
}

/// Seals `plaintext` for the browser whose subscription carries `p256dh`
/// (its public key, 65 bytes) and `auth` (its secret, 16 bytes).
///
/// `ephemeral` and `salt` must be fresh random bytes for every message.
pub fn seal(
    p256dh: &[u8],
    auth: &[u8],
    plaintext: &[u8],
    ephemeral: &[u8; 32],
    salt: &[u8; 16],
) -> Result<Vec<u8>, PushError> {
    if auth.len() != 16 {
        return Err(PushError::BrowserSecret);
    }
    // One byte closes the record (RFC 8188: 0x02 marks the last one).
    if plaintext.len() + 1 + OVERHEAD > MAX_BODY {
        return Err(PushError::TooLong);
    }
    let browser = PublicKey::from_sec1_bytes(p256dh).map_err(|_| PushError::BrowserKey)?;
    let browser_point = browser.to_encoded_point(false);
    let ours = SecretKey::from_slice(ephemeral).map_err(|_| PushError::Random)?;
    let ours_point = ours.public_key().to_encoded_point(false);
    let shared = diffie_hellman(ours.to_nonzero_scalar(), browser.as_affine());

    // RFC 8291, section 3.4: the browser's secret binds the key to this
    // subscription, the two public keys to this exchange.
    let mut key_info = Vec::with_capacity(14 + 65 + 65);
    key_info.extend_from_slice(b"WebPush: info\0");
    key_info.extend_from_slice(browser_point.as_bytes());
    key_info.extend_from_slice(ours_point.as_bytes());
    let mut ikm = [0u8; 32];
    Hkdf::<Sha256>::new(Some(auth), shared.raw_secret_bytes().as_slice())
        .expand(&key_info, &mut ikm)
        .map_err(|_| PushError::Random)?;

    // RFC 8188: the content key and the nonce of the only record.
    let prk = Hkdf::<Sha256>::new(Some(salt), &ikm);
    let mut key = [0u8; 16];
    let mut nonce = [0u8; 12];
    prk.expand(b"Content-Encoding: aes128gcm\0", &mut key)
        .map_err(|_| PushError::Random)?;
    prk.expand(b"Content-Encoding: nonce\0", &mut nonce)
        .map_err(|_| PushError::Random)?;

    let mut record = Vec::with_capacity(plaintext.len() + 1);
    record.extend_from_slice(plaintext);
    record.push(2);
    let sealed = Aes128Gcm::new_from_slice(&key)
        .map_err(|_| PushError::Random)?
        .encrypt(Nonce::from_slice(&nonce), record.as_slice())
        .map_err(|_| PushError::TooLong)?;

    let mut body = Vec::with_capacity(OVERHEAD + plaintext.len() + 1);
    body.extend_from_slice(salt);
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(65);
    body.extend_from_slice(ours_point.as_bytes());
    body.extend_from_slice(&sealed);
    Ok(body)
}

/// The server's identity towards the push services: a P-256 key. A browser
/// subscribes for this key alone, and a push service takes messages for
/// that subscription only from who signs with it.
pub struct VapidKey {
    signing: SigningKey,
}

impl VapidKey {
    /// From 32 secret bytes; `None` if they cannot be a key (practically
    /// never: draw again).
    pub fn from_bytes(secret: &[u8]) -> Option<Self> {
        SigningKey::from_slice(secret)
            .ok()
            .map(|signing| Self { signing })
    }

    /// The public key as browsers want it (`applicationServerKey`) and as
    /// push services want it in the `k` of the pass.
    pub fn public(&self) -> String {
        B64.encode(
            self.signing
                .verifying_key()
                .to_encoded_point(false)
                .as_bytes(),
        )
    }

    /// The `Authorization` header for one push service.
    ///
    /// - `audience`: the origin of the subscription's address, see [`audience`].
    /// - `subject`: who to contact about this sender, a URL or `mailto:`.
    /// - `now`: seconds since 1970. The pass lasts [`PASS_SECONDS`].
    pub fn pass(&self, audience: &str, subject: &str, now: u64) -> String {
        #[derive(Serialize)]
        struct Claims<'a> {
            aud: &'a str,
            exp: u64,
            sub: &'a str,
        }
        let header = B64.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = serde_json::to_vec(&Claims {
            aud: audience,
            exp: now + PASS_SECONDS,
            sub: subject,
        })
        .unwrap_or_default();
        let signed = format!("{header}.{}", B64.encode(claims));
        // ES256 wants the two halves of the signature side by side, which
        // is how this library writes them.
        let signature: Signature = self.signing.sign(signed.as_bytes());
        format!(
            "vapid t={signed}.{}, k={}",
            B64.encode(signature.to_bytes()),
            self.public()
        )
    }
}

/// The push services Trillo sends to: the ones of the browsers people
/// have. The address comes from the phone, so without this list a
/// tampered client could make the server call any address it likes.
const SERVICES: &[&str] = &[
    // Chrome, Edge, Samsung Internet, Brave (Firebase Cloud Messaging).
    "fcm.googleapis.com",
    // Safari, on iPhone and Mac.
    ".push.apple.com",
    // Firefox.
    ".push.services.mozilla.com",
    // Edge on Windows.
    ".notify.windows.com",
];

/// The origin of a subscription's address (`https://host`), which is the
/// audience of the pass; `None` if the address is not one of a push
/// service Trillo knows.
///
/// With `local`, an address on this very machine is taken too
/// (`http://127.0.0.1:port/…`): for the automatic tests, which play the
/// push service themselves.
pub fn audience(endpoint: &str, local: bool) -> Option<String> {
    if local && let Some(rest) = endpoint.strip_prefix("http://127.0.0.1:") {
        let port = rest.split('/').next()?;
        let numeric =
            !port.is_empty() && port.len() <= 5 && port.bytes().all(|b| b.is_ascii_digit());
        return numeric.then(|| format!("http://127.0.0.1:{port}"));
    }
    let rest = endpoint.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    // No port, no user, nothing but a plain host name.
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
    {
        return None;
    }
    let known = SERVICES
        .iter()
        .any(|service| match service.strip_prefix('.') {
            Some(parent) => host
                .strip_suffix(parent)
                .is_some_and(|sub| sub.len() > 1 && sub.ends_with('.')),
            None => host == *service,
        });
    known.then(|| format!("https://{host}"))
}

/// Decodes a key or secret as browsers give it (`base64url`, padded or not).
pub fn decode(text: &str) -> Option<Vec<u8>> {
    B64.decode(text.trim_end_matches('=')).ok()
}

/// What a notification is about. It says who and in which conversation,
/// never what: the server cannot read messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum About {
    Message,
    Trillo,
    Call { video: bool },
}

/// Where: the server knows the kind of a conversation, not its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Direct,
    Group,
    Team,
}

/// One notification, written the way browsers show by themselves
/// ("declarative web push", in the W3C Push API): a phone that knows the
/// format shows it even if the app's own code cannot run, and for the
/// others the app's service worker reads the same fields.
pub fn notification(origin: &str, chat: &str, from: &str, about: About, place: Place) -> Vec<u8> {
    #[derive(Serialize)]
    struct Data<'a> {
        chat: &'a str,
        about: &'a str,
    }
    #[derive(Serialize)]
    struct Shown<'a> {
        title: &'a str,
        body: &'a str,
        navigate: String,
        tag: String,
        lang: &'a str,
        renotify: bool,
        #[serde(rename = "requireInteraction")]
        require_interaction: bool,
        data: Data<'a>,
    }
    #[derive(Serialize)]
    struct Message<'a> {
        web_push: u16,
        notification: Shown<'a>,
    }
    let word = match about {
        About::Message => "message",
        About::Trillo => "trillo",
        About::Call { .. } => "call",
    };
    let body = match (about, place) {
        (About::Message, Place::Direct) => "Nuovo messaggio",
        (About::Message, Place::Group) => "Nuovo messaggio in un gruppo",
        (About::Message, Place::Team) => "Nuovo messaggio nel gruppo del team",
        (About::Trillo, Place::Direct) => "Ti ha mandato un trillo",
        (About::Trillo, Place::Group) => "Ha mandato un trillo in un gruppo",
        (About::Trillo, Place::Team) => "Ha mandato un trillo nel gruppo del team",
        (About::Call { video: false }, Place::Direct) => "Ti sta chiamando: tocca per rispondere",
        (About::Call { video: true }, Place::Direct) => "Videochiamata: tocca per rispondere",
        (About::Call { video: false }, Place::Group) => {
            "Ha avviato una chiamata in un gruppo: tocca per entrare"
        }
        (About::Call { video: true }, Place::Group) => {
            "Ha avviato una videochiamata in un gruppo: tocca per entrare"
        }
        (About::Call { video: false }, Place::Team) => {
            "Ha avviato una chiamata nel gruppo del team: tocca per entrare"
        }
        (About::Call { video: true }, Place::Team) => {
            "Ha avviato una videochiamata nel gruppo del team: tocca per entrare"
        }
    };
    // A person's name is at most a line; cut on a character, not a byte.
    let title: String = from.chars().take(80).collect();
    serde_json::to_vec(&Message {
        // The number that says "this is a declarative message" (RFC 8030's).
        web_push: 8030,
        notification: Shown {
            title: if title.trim().is_empty() {
                "Trillo"
            } else {
                &title
            },
            body,
            navigate: format!("{origin}/?chat={chat}"),
            // One notification per conversation and kind: the next
            // message takes the place of the one before.
            tag: format!("{word}:{chat}"),
            lang: "it",
            renotify: true,
            require_interaction: matches!(about, About::Call { .. }),
            data: Data { chat, about: word },
        },
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::{VerifyingKey, signature::Verifier};

    fn b64(text: &str) -> Vec<u8> {
        decode(text).unwrap()
    }

    /// Opens a sealed message as the browser would, with its private key.
    fn open(body: &[u8], browser_private: &[u8], auth: &[u8]) -> Vec<u8> {
        let salt = &body[..16];
        assert_eq!(body[16..20], RECORD_SIZE.to_be_bytes());
        assert_eq!(body[20], 65);
        let sender = PublicKey::from_sec1_bytes(&body[21..86]).unwrap();
        let browser = SecretKey::from_slice(browser_private).unwrap();
        let shared = diffie_hellman(browser.to_nonzero_scalar(), sender.as_affine());
        let mut key_info = b"WebPush: info\0".to_vec();
        key_info.extend_from_slice(browser.public_key().to_encoded_point(false).as_bytes());
        key_info.extend_from_slice(&body[21..86]);
        let mut ikm = [0u8; 32];
        Hkdf::<Sha256>::new(Some(auth), shared.raw_secret_bytes().as_slice())
            .expand(&key_info, &mut ikm)
            .unwrap();
        let prk = Hkdf::<Sha256>::new(Some(salt), &ikm);
        let (mut key, mut nonce) = ([0u8; 16], [0u8; 12]);
        prk.expand(b"Content-Encoding: aes128gcm\0", &mut key)
            .unwrap();
        prk.expand(b"Content-Encoding: nonce\0", &mut nonce)
            .unwrap();
        let mut record = Aes128Gcm::new_from_slice(&key)
            .unwrap()
            .decrypt(Nonce::from_slice(&nonce), &body[86..])
            .unwrap();
        assert_eq!(record.pop(), Some(2), "the record's closing byte");
        record
    }

    // The example of RFC 8291 (section 5 and appendix A).
    const PLAINTEXT: &str = "V2hlbiBJIGdyb3cgdXAsIEkgd2FudCB0byBiZSBhIHdhdGVybWVsb24";
    const AS_PRIVATE: &str = "yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw";
    const UA_PUBLIC: &str =
        "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    const UA_PRIVATE: &str = "q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94";
    const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";
    const SALT: &str = "DGv6ra1nlYgDCS1FRnbzlw";
    const HEADER: &str = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8";

    fn rfc_example() -> Vec<u8> {
        seal(
            &b64(UA_PUBLIC),
            &b64(AUTH),
            &b64(PLAINTEXT),
            b64(AS_PRIVATE).as_slice().try_into().unwrap(),
            b64(SALT).as_slice().try_into().unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn seals_like_the_example_in_the_rfc() {
        let body = rfc_example();
        assert_eq!(B64.encode(&body[..86]), HEADER);
        assert_eq!(
            String::from_utf8(open(&body, &b64(UA_PRIVATE), &b64(AUTH))).unwrap(),
            "When I grow up, I want to be a watermelon"
        );
    }

    #[test]
    fn derives_the_keys_of_the_rfc() {
        // The same steps as `seal`, checked against the values the RFC
        // prints one by one: a mistake in a label would still "open" above
        // only because `open` shares it.
        let browser = PublicKey::from_sec1_bytes(&b64(UA_PUBLIC)).unwrap();
        let ours = SecretKey::from_slice(&b64(AS_PRIVATE)).unwrap();
        let shared = diffie_hellman(ours.to_nonzero_scalar(), browser.as_affine());
        assert_eq!(
            B64.encode(shared.raw_secret_bytes()),
            "kyrL1jIIOHEzg3sM2ZWRHDRB62YACZhhSlknJ672kSs"
        );
        let mut key_info = b"WebPush: info\0".to_vec();
        key_info.extend_from_slice(&b64(UA_PUBLIC));
        key_info.extend_from_slice(ours.public_key().to_encoded_point(false).as_bytes());
        let mut ikm = [0u8; 32];
        Hkdf::<Sha256>::new(Some(&b64(AUTH)), shared.raw_secret_bytes().as_slice())
            .expand(&key_info, &mut ikm)
            .unwrap();
        assert_eq!(
            B64.encode(ikm),
            "S4lYMb_L0FxCeq0WhDx813KgSYqU26kOyzWUdsXYyrg"
        );
        let prk = Hkdf::<Sha256>::new(Some(&b64(SALT)), &ikm);
        let (mut key, mut nonce) = ([0u8; 16], [0u8; 12]);
        prk.expand(b"Content-Encoding: aes128gcm\0", &mut key)
            .unwrap();
        prk.expand(b"Content-Encoding: nonce\0", &mut nonce)
            .unwrap();
        assert_eq!(B64.encode(key), "oIhVW04MRdy2XN9CiKLxTg");
        assert_eq!(B64.encode(nonce), "4h_95klXJ5E_qnoN");
    }

    #[test]
    fn refuses_what_cannot_be_sealed() {
        let (key, auth) = (b64(UA_PUBLIC), b64(AUTH));
        let (e, s) = ([7u8; 32], [1u8; 16]);
        assert_eq!(
            seal(&key[..64], &auth, b"x", &e, &s),
            Err(PushError::BrowserKey)
        );
        assert_eq!(
            seal(&key, &auth[..15], b"x", &e, &s),
            Err(PushError::BrowserSecret)
        );
        assert_eq!(
            seal(&key, &auth, b"x", &[0u8; 32], &s),
            Err(PushError::Random)
        );
        let long = vec![b'a'; MAX_BODY - OVERHEAD];
        assert_eq!(seal(&key, &auth, &long, &e, &s), Err(PushError::TooLong));
        let fits = &long[..long.len() - 1];
        assert_eq!(seal(&key, &auth, fits, &e, &s).unwrap().len(), MAX_BODY);
    }

    #[test]
    fn the_pass_is_signed_and_says_who_for_whom_until_when() {
        let key = VapidKey::from_bytes(&[9u8; 32]).unwrap();
        let pass = key.pass(
            "https://web.push.apple.com",
            "https://trillo.example",
            1_000,
        );
        let rest = pass.strip_prefix("vapid t=").unwrap();
        let (token, public) = rest.split_once(", k=").unwrap();
        assert_eq!(public, key.public());
        assert_eq!(b64(public).len(), 65);
        let parts: Vec<&str> = token.split('.').collect();
        assert_eq!(parts.len(), 3);
        assert_eq!(b64(parts[0]), br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims: serde_json::Value = serde_json::from_slice(&b64(parts[1])).unwrap();
        assert_eq!(claims["aud"], "https://web.push.apple.com");
        assert_eq!(claims["sub"], "https://trillo.example");
        assert_eq!(claims["exp"], 1_000 + PASS_SECONDS);
        let signature = Signature::from_slice(&b64(parts[2])).unwrap();
        let signed = format!("{}.{}", parts[0], parts[1]);
        VerifyingKey::from_sec1_bytes(&b64(public))
            .unwrap()
            .verify(signed.as_bytes(), &signature)
            .unwrap();
        assert!(VapidKey::from_bytes(&[0u8; 32]).is_none());
    }

    #[test]
    fn only_known_push_services_are_called() {
        let yes = [
            (
                "https://fcm.googleapis.com/fcm/send/abc",
                "https://fcm.googleapis.com",
            ),
            (
                "https://web.push.apple.com/QGx",
                "https://web.push.apple.com",
            ),
            (
                "https://updates.push.services.mozilla.com/wpush/v2/x",
                "https://updates.push.services.mozilla.com",
            ),
            (
                "https://db5p.notify.windows.com/w/?token=x",
                "https://db5p.notify.windows.com",
            ),
        ];
        for (endpoint, origin) in yes {
            assert_eq!(
                audience(endpoint, false).as_deref(),
                Some(origin),
                "{endpoint}"
            );
        }
        for no in [
            "http://fcm.googleapis.com/fcm/send/abc",
            "https://fcm.googleapis.com.evil.example/x",
            "https://evilfcm.googleapis.com/x",
            "https://push.apple.com/x",
            "https://.push.apple.com/x",
            "https://x.push.apple.com:8443/x",
            "https://user@web.push.apple.com/x",
            "https://web.push.apple.com@evil.example/x",
            "https://WEB.push.apple.com/x",
            "https://127.0.0.1/x",
            "http://127.0.0.1:9000/x",
            "",
        ] {
            assert_eq!(audience(no, false), None, "{no}");
        }
        assert_eq!(
            audience("http://127.0.0.1:9000/p/1", true).as_deref(),
            Some("http://127.0.0.1:9000")
        );
        for no in [
            "http://127.0.0.1:/x",
            "http://127.0.0.1:90a/x",
            "http://127.0.0.1.evil.example:80/x",
            "http://localhost:9000/x",
        ] {
            assert_eq!(audience(no, true), None, "{no}");
        }
    }

    #[test]
    fn a_notification_says_who_and_where_but_not_what() {
        let text = notification(
            "https://trillo.example",
            "c_1",
            "Giulia Ferri",
            About::Message,
            Place::Direct,
        );
        let v: serde_json::Value = serde_json::from_slice(&text).unwrap();
        assert_eq!(v["web_push"], 8030);
        assert_eq!(v["notification"]["title"], "Giulia Ferri");
        assert_eq!(v["notification"]["body"], "Nuovo messaggio");
        assert_eq!(
            v["notification"]["navigate"],
            "https://trillo.example/?chat=c_1"
        );
        assert_eq!(v["notification"]["tag"], "message:c_1");
        assert_eq!(v["notification"]["requireInteraction"], false);
        assert_eq!(v["notification"]["data"]["about"], "message");
        let call = notification(
            "https://t.example",
            "c_1",
            "",
            About::Call { video: true },
            Place::Group,
        );
        let v: serde_json::Value = serde_json::from_slice(&call).unwrap();
        assert_eq!(v["notification"]["title"], "Trillo");
        assert_eq!(v["notification"]["requireInteraction"], true);
        assert_eq!(v["notification"]["data"]["about"], "call");
        // Even the longest name fits in one sealed message.
        let long = notification(
            "https://t.example",
            &"c".repeat(40),
            &"é".repeat(500),
            About::Trillo,
            Place::Team,
        );
        assert!(long.len() + 1 + OVERHEAD <= MAX_BODY, "{}", long.len());
    }
}
