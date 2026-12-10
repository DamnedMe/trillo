//! Linking a second device (a phone) to an account.
//!
//! The device that is already signed in shows a QR code. In it there is a
//! [`LinkSecret`]: 32 random bytes that the server never sees, because they
//! travel in the part of the address after `#`, which browsers keep to
//! themselves. Whoever scans the code proves it to the first device with
//! [`LinkSecret::proof`], and both show the same [`LinkSecret::code`] so
//! that the person can tell their own phone from somebody else's who
//! photographed the screen.
//!
//! The server only carries messages: it cannot forge a proof, and so it
//! cannot attach a device of its own to an account.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chacha20poly1305::aead::{OsRng, rand_core::RngCore};
use hkdf::Hkdf;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

pub const LINK_SECRET_LEN: usize = 32;
pub const CLAIM_SECRET_LEN: usize = 32;

const PROOF_LABEL: &[u8] = b"trillo/link-proof/v1";
const CODE_LABEL: &[u8] = b"trillo/link-code/v1";
const HISTORY_LABEL: &[u8] = b"trillo/link-history/v1";

/// The secret inside the QR code.
#[derive(Clone, PartialEq, Eq)]
pub struct LinkSecret([u8; LINK_SECRET_LEN]);

impl std::fmt::Debug for LinkSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LinkSecret(..)")
    }
}

impl LinkSecret {
    pub fn generate() -> Self {
        let mut bytes = [0u8; LINK_SECRET_LEN];
        OsRng.fill_bytes(&mut bytes);
        Self(bytes)
    }

    /// Proves, to who knows the secret, that this claim comes from somebody
    /// who knows it too, and that the server did not change its details.
    pub fn proof(&self, link_id: &str, claim_hash: &[u8], device_name: &str) -> Vec<u8> {
        self.mac(PROOF_LABEL, link_id, claim_hash, device_name)
            .finalize()
            .into_bytes()
            .to_vec()
    }

    /// Checks a [`LinkSecret::proof`], in constant time.
    pub fn verify(
        &self,
        link_id: &str,
        claim_hash: &[u8],
        device_name: &str,
        proof: &[u8],
    ) -> bool {
        self.mac(PROOF_LABEL, link_id, claim_hash, device_name)
            .verify_slice(proof)
            .is_ok()
    }

    /// Six digits that both devices show, written as `123 456`.
    pub fn code(&self, link_id: &str, claim_hash: &[u8]) -> String {
        let tag = self
            .mac(CODE_LABEL, link_id, claim_hash, "")
            .finalize()
            .into_bytes();
        let number = u32::from_be_bytes([tag[0], tag[1], tag[2], tag[3]]) % 1_000_000;
        format!("{:03} {:03}", number / 1000, number % 1000)
    }

    /// The key that encrypts the chat history handed to the new device.
    pub fn history_key(&self) -> [u8; 32] {
        let mut key = [0u8; 32];
        Hkdf::<Sha256>::new(None, &self.0)
            .expand(HISTORY_LABEL, &mut key)
            .expect("32 bytes is a valid HKDF-SHA256 output length");
        key
    }

    fn mac(
        &self,
        label: &[u8],
        link_id: &str,
        claim_hash: &[u8],
        device_name: &str,
    ) -> Hmac<Sha256> {
        let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(&self.0)
            .expect("HMAC takes a key of any length");
        // Each part is preceded by its length, so parts cannot run into
        // one another.
        for part in [
            label,
            link_id.as_bytes(),
            claim_hash,
            device_name.as_bytes(),
        ] {
            mac.update(&(part.len() as u32).to_be_bytes());
            mac.update(part);
        }
        mac
    }
}

/// What the QR code says after the server's address: `<link id>.<secret>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkCode {
    pub link_id: String,
    pub secret: LinkSecret,
}

impl LinkCode {
    /// The text to put after `#collega=` in the address.
    pub fn encode(&self) -> String {
        format!("{}.{}", self.link_id, URL_SAFE_NO_PAD.encode(self.secret.0))
    }

    pub fn parse(text: &str) -> Option<Self> {
        let (link_id, secret) = text.trim().split_once('.')?;
        let bytes: [u8; LINK_SECRET_LEN] = URL_SAFE_NO_PAD.decode(secret).ok()?.try_into().ok()?;
        let plain = !link_id.is_empty()
            && link_id.len() <= 64
            && link_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_');
        plain.then(|| Self {
            link_id: link_id.to_string(),
            secret: LinkSecret(bytes),
        })
    }
}

/// The new device's own secret: its hash goes with the claim, the secret
/// itself collects the account once the claim is confirmed.
pub fn new_claim_secret() -> [u8; CLAIM_SECRET_LEN] {
    let mut bytes = [0u8; CLAIM_SECRET_LEN];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

pub fn claim_hash(claim_secret: &[u8]) -> Vec<u8> {
    Sha256::digest(claim_secret).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_survives_the_qr() {
        let code = LinkCode {
            link_id: "l_0123abcd".into(),
            secret: LinkSecret::generate(),
        };
        let text = code.encode();
        assert_eq!(LinkCode::parse(&text), Some(code));
        assert!(text.len() < 64, "short enough for a small QR: {text}");
        assert_eq!(LinkCode::parse("senza-punto"), None);
        assert_eq!(LinkCode::parse("l_1.troppo-corto"), None);
        assert_eq!(LinkCode::parse("../x.AAAA"), None);
    }

    #[test]
    fn only_who_knows_the_secret_can_claim() {
        let secret = LinkSecret::generate();
        let hash = claim_hash(&new_claim_secret());
        let proof = secret.proof("l_1", &hash, "iPhone");
        assert!(secret.verify("l_1", &hash, "iPhone", &proof));
        // Another secret, or any detail changed on the way, and it fails.
        assert!(!LinkSecret::generate().verify("l_1", &hash, "iPhone", &proof));
        assert!(!secret.verify("l_2", &hash, "iPhone", &proof));
        assert!(!secret.verify("l_1", &hash, "iPhone di un altro", &proof));
        assert!(!secret.verify("l_1", &claim_hash(b"altro"), "iPhone", &proof));
    }

    #[test]
    fn both_sides_read_the_same_six_digits() {
        let secret = LinkSecret::generate();
        let mine = claim_hash(&new_claim_secret());
        let code = secret.code("l_1", &mine);
        assert_eq!(code, secret.clone().code("l_1", &mine));
        assert_eq!(code.len(), 7);
        assert!(code.chars().all(|c| c.is_ascii_digit() || c == ' '));
        // Another phone claiming the same link shows other digits.
        assert_ne!(code, secret.code("l_1", &claim_hash(&new_claim_secret())));
    }

    #[test]
    fn the_history_key_is_not_the_secret() {
        let secret = LinkSecret::generate();
        assert_ne!(secret.history_key(), secret.0);
        assert_eq!(secret.history_key(), secret.clone().history_key());
    }
}
