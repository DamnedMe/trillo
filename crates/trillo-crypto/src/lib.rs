//! End-to-end encryption for Trillo.
//!
//! Phase 3 adds the MLS groups (OpenMLS). Today this crate only holds the
//! derivation of the call key, which the video-call prototype already uses:
//! every participant derives the same frame key from a secret they share,
//! so the media server forwards frames it cannot read.

use hkdf::Hkdf;
use sha2::Sha256;

/// Length in bytes of a call (frame encryption) key.
pub const CALL_KEY_LEN: usize = 32;

const CALL_KEY_INFO: &[u8] = b"trillo/call-frame-key/v1";

/// Derives the frame key for one call room from a group secret.
///
/// In phase 3 `group_secret` is the MLS exporter secret of the conversation,
/// so the key changes whenever somebody joins or leaves the group. In the
/// prototype it is a passphrase shared by the people in the call.
pub fn derive_call_key(group_secret: &[u8], room: &str) -> [u8; CALL_KEY_LEN] {
    let hk = Hkdf::<Sha256>::new(Some(room.as_bytes()), group_secret);
    let mut key = [0u8; CALL_KEY_LEN];
    hk.expand(CALL_KEY_INFO, &mut key)
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_secret_and_room_give_same_key() {
        assert_eq!(
            derive_call_key(b"segreto", "team"),
            derive_call_key(b"segreto", "team")
        );
    }

    #[test]
    fn room_and_secret_both_change_the_key() {
        let base = derive_call_key(b"segreto", "team");
        assert_ne!(base, derive_call_key(b"segreto", "altro"));
        assert_ne!(base, derive_call_key(b"diverso", "team"));
    }
}
