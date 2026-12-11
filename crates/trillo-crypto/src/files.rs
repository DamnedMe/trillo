//! Encryption of shared files (XChaCha20-Poly1305).
//!
//! Every file gets its own random key. The server stores only the
//! ciphertext; the key travels inside the MLS-encrypted chat message that
//! announces the file, so only the members of the chat can open it.

use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, AeadCore, KeyInit, OsRng},
};

/// Length of a file key.
pub const FILE_KEY_LEN: usize = 32;
const NONCE_LEN: usize = 24;

/// The file could not be decrypted: wrong key, or altered on the way.
#[derive(Debug, thiserror::Error)]
#[error("il file è danneggiato o la chiave non è giusta")]
pub struct FileDecryptError;

/// Encrypts a file with a fresh key. Returns the key and `nonce || ciphertext`.
pub fn encrypt_file(plain: &[u8]) -> ([u8; FILE_KEY_LEN], Vec<u8>) {
    let key: [u8; FILE_KEY_LEN] = XChaCha20Poly1305::generate_key(&mut OsRng).into();
    let sealed = seal(&key, plain);
    (key, sealed)
}

/// Encrypts with a key the two sides already share, used once: returns
/// `nonce || ciphertext`, for [`decrypt_file`].
pub fn seal(key: &[u8; FILE_KEY_LEN], plain: &[u8]) -> Vec<u8> {
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let ciphertext = XChaCha20Poly1305::new(key.into())
        .encrypt(&nonce, plain)
        .expect("XChaCha20-Poly1305 encryption of an in-memory buffer cannot fail");
    let mut out = Vec::with_capacity(NONCE_LEN + ciphertext.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ciphertext);
    out
}

/// Decrypts what [`encrypt_file`] produced.
pub fn decrypt_file(key: &[u8; FILE_KEY_LEN], sealed: &[u8]) -> Result<Vec<u8>, FileDecryptError> {
    if sealed.len() < NONCE_LEN {
        return Err(FileDecryptError);
    }
    let (nonce, ciphertext) = sealed.split_at(NONCE_LEN);
    XChaCha20Poly1305::new(key.into())
        .decrypt(XNonce::from_slice(nonce), ciphertext)
        .map_err(|_| FileDecryptError)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_tamper_detection() {
        let (key, mut sealed) = encrypt_file(b"preventivo.pdf");
        assert_eq!(decrypt_file(&key, &sealed).unwrap(), b"preventivo.pdf");
        let last = sealed.len() - 1;
        sealed[last] ^= 1;
        assert!(decrypt_file(&key, &sealed).is_err());
        assert!(decrypt_file(&[0; FILE_KEY_LEN], &sealed).is_err());
    }

    #[test]
    fn every_file_gets_its_own_key() {
        assert_ne!(encrypt_file(b"a").0, encrypt_file(b"a").0);
    }
}
