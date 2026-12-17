//! The backup of the chats, in the folder of the files' backup (ADR 023).
//!
//! The server lets old messages go, and what it held could not be read
//! again anyway: the readable copy is each device's own archive. So once a
//! month the computer writes its archive (the same copy a newly linked
//! device receives, see [`crate::history`]) into the backup folder,
//! squeezed and encrypted with a key made from a password the person
//! chooses once. The computer keeps the key, not the password; on another
//! computer of the same account the same password gives the same key, and
//! the chats come back from the folder.
//!
//! The file: [`MAGIC`], then the sealed bytes (`trillo_crypto::files`).

use std::path::{Path, PathBuf};

use trillo_crypto::files::{decrypt_file, seal};

/// What a backup of the chats starts with.
const MAGIC: &[u8] = b"TRILLO-CHAT-1\n";
/// Its name in the backup folder, and the one before it.
pub const FILE_NAME: &str = "Trillo chat.backup";
const PREVIOUS_NAME: &str = "Trillo chat (precedente).backup";
/// A password shorter than this is refused.
pub const SHORTEST_PASSWORD: usize = 8;

/// The key of the chats' backup of one account.
#[derive(Clone, PartialEq, Eq)]
pub struct BackupKey([u8; 32]);

impl std::fmt::Debug for BackupKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BackupKey(…)")
    }
}

impl BackupKey {
    /// The key of `password` for the account `user` (Argon2id; the
    /// account is the salt, so every device of it gets the same key).
    pub fn from_password(password: &str, user: &str) -> Result<Self, String> {
        if password.chars().count() < SHORTEST_PASSWORD {
            return Err(format!(
                "la password deve avere almeno {SHORTEST_PASSWORD} caratteri"
            ));
        }
        let salt = format!("trillo-backup-chat:{user}");
        let mut key = [0u8; 32];
        argon2::Argon2::default()
            .hash_password_into(password.as_bytes(), salt.as_bytes(), &mut key)
            .map_err(|e| format!("chiave non creata: {e}"))?;
        Ok(Self(key))
    }

    /// As it is kept in the settings.
    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn from_hex(hex: &str) -> Option<Self> {
        if hex.len() != 64 {
            return None;
        }
        let mut key = [0u8; 32];
        for (i, byte) in key.iter_mut().enumerate() {
            *byte = u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()?;
        }
        Some(Self(key))
    }
}

/// Writes the backup of the chats (`archive`: a history's bytes) into
/// `folder`; the one there before becomes the previous one.
pub fn write(folder: &Path, key: &BackupKey, archive: &[u8]) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let squeezed = miniz_oxide::deflate::compress_to_vec(archive, 6);
    let mut bytes = MAGIC.to_vec();
    bytes.extend(seal(&key.0, &squeezed));
    let path = folder.join(FILE_NAME);
    let tmp = folder.join(format!("{FILE_NAME}.part"));
    std::fs::write(&tmp, &bytes)?;
    if path.is_file() {
        std::fs::rename(&path, folder.join(PREVIOUS_NAME))?;
    }
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

/// The archive in a backup of the chats, if `key` opens it.
pub fn read(path: &Path, key: &BackupKey) -> Result<Vec<u8>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("backup non letto: {e}"))?;
    let sealed = bytes
        .strip_prefix(MAGIC)
        .ok_or("questo file non è un backup delle chat di Trillo")?;
    let squeezed = decrypt_file(&key.0, sealed)
        .map_err(|_| "la password non è quella di questo backup".to_string())?;
    crate::files::unsqueeze(&squeezed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_password_of_the_same_account_opens_it() {
        let tmp = tempfile::tempdir().unwrap();
        let key = BackupKey::from_password("cavallo pazzo", "u_damian").unwrap();
        assert_eq!(BackupKey::from_hex(&key.to_hex()), Some(key.clone()));
        let archive = b"{\"chat\":\"ciao\"}".repeat(100);
        let path = write(tmp.path(), &key, &archive).unwrap();
        assert!(
            !std::fs::read(&path)
                .unwrap()
                .windows(4)
                .any(|w| w == b"ciao")
        );
        // Another computer of the same account, the same password.
        let again = BackupKey::from_password("cavallo pazzo", "u_damian").unwrap();
        assert_eq!(read(&path, &again).unwrap(), archive);
        let wrong = BackupKey::from_password("cavallo savio", "u_damian").unwrap();
        assert!(read(&path, &wrong).unwrap_err().contains("password"));
        let other = BackupKey::from_password("cavallo pazzo", "u_luca").unwrap();
        assert!(read(&path, &other).is_err());
        assert!(BackupKey::from_password("corta", "u").is_err());
        // The next month: the last one stays as the previous.
        write(tmp.path(), &key, b"{}").unwrap();
        assert!(tmp.path().join(PREVIOUS_NAME).is_file());
        assert_eq!(read(&path, &key).unwrap(), b"{}");
    }
}
