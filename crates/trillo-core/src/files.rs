//! Files shared in chats, besides the server ("consegna e cancella").
//!
//! The server keeps a file only until the computers of a chat's members
//! downloaded it, 30 days at most (see the Worker's `team/files.rs`). So:
//!
//! - every computer keeps the encrypted bytes of each file it sent or
//!   received ([`Keep`]), downloaded in the background as messages arrive;
//! - one computer can also write a monthly archive of those bytes into a
//!   folder its owner picks (a folder Google Drive, OneDrive or MEGA keep
//!   in their cloud does the rest), and finds files there again;
//! - a device that finds a file gone asks the chat for it
//!   ([`crate::content::Body::FileWanted`]) and a computer that has it
//!   uploads it again.
//!
//! Before encryption, what shrinks is squeezed ([`squeeze`]): text and
//! tables a lot, photos and videos not at all (they are left as they are).
//!
//! The archive holds the bytes still encrypted, one key per file, the keys
//! being in the messages: whoever reads the cloud folder reads nothing.

use rusqlite::{OptionalExtension, params};

#[cfg(test)]
use crate::content::Body;
use crate::content::{Content, FileRef};
use crate::store::{Store, StoreResult};

/// A file is squeezed only if this leaves at most 90% of it.
const WORTH_SQUEEZING: f64 = 0.9;

/// The bytes deflated, when that makes them clearly smaller. Already
/// compressed kinds (pictures, videos, archives, office files) are not
/// even tried.
pub fn squeeze(name: &str, mime: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < 1024 || !worth_trying(name, mime) {
        return None;
    }
    let squeezed = miniz_oxide::deflate::compress_to_vec(bytes, 6);
    ((squeezed.len() as f64) <= bytes.len() as f64 * WORTH_SQUEEZING).then_some(squeezed)
}

/// The bytes of a squeezed file as they were.
pub fn unsqueeze(bytes: &[u8]) -> Result<Vec<u8>, String> {
    miniz_oxide::inflate::decompress_to_vec_with_limit(
        bytes,
        trillo_protocol::api::MAX_BLOB_SIZE * 20,
    )
    .map_err(|e| format!("file compresso non leggibile: {e:?}"))
}

fn worth_trying(name: &str, mime: &str) -> bool {
    let already = [
        "image/",
        "video/",
        "audio/",
        "application/zip",
        "application/gzip",
        "application/x-7z",
        "application/x-rar",
        "application/pdf",
        "application/vnd.openxmlformats",
    ];
    if already.iter().any(|p| mime.starts_with(p)) {
        return false;
    }
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    let packed = [
        "jpg", "jpeg", "png", "gif", "webp", "heic", "mp4", "mov", "mkv", "webm", "mp3", "m4a",
        "ogg", "opus", "zip", "7z", "rar", "gz", "xz", "zst", "docx", "xlsx", "pptx", "odt", "ods",
        "odp", "pdf", "trv", "apk", "jar",
    ];
    !ext.is_some_and(|e| packed.contains(&e.as_str()))
}

/// A file a message points at, as this device knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownFile {
    pub file: FileRef,
    pub chat: String,
    pub sender: String,
    pub at: i64,
}

impl Store {
    /// Notes the files a message points at.
    pub fn register_files(
        &self,
        chat: &str,
        content: &Content,
        sender: &str,
        at: i64,
    ) -> StoreResult<()> {
        for file in FileRef::all_in(&content.body) {
            self.db().execute(
                "INSERT OR IGNORE INTO files (blob, chat_id, sender, at, file) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    file.blob,
                    chat,
                    sender,
                    at,
                    serde_json::to_string(file).unwrap_or_default()
                ],
            )?;
        }
        Ok(())
    }

    /// Notes the files of every message here (those that came before this
    /// version, or with a history from another device).
    pub fn register_all_files(&self) -> StoreResult<()> {
        let mut stmt = self.db().prepare(
            "SELECT chat_id, sender, at, body FROM messages \
             WHERE deleted = 0 AND body LIKE '%\"blob\"%'",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<StoreResult<Vec<_>>>()?;
        for (chat, sender, at, body) in rows {
            if let Ok(content) = serde_json::from_str::<Content>(&body) {
                self.register_files(&chat, &content, &sender, at)?;
            }
        }
        Ok(())
    }

    /// Every file of a message still here, oldest first.
    pub fn known_files(&self) -> StoreResult<Vec<KnownFile>> {
        let mut stmt = self
            .db()
            .prepare("SELECT file, chat_id, sender, at FROM files ORDER BY at")?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })?
            .collect::<StoreResult<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(file, chat, sender, at)| {
                Some(KnownFile {
                    file: serde_json::from_str(&file).ok()?,
                    chat,
                    sender,
                    at,
                })
            })
            .collect())
    }

    pub fn known_file(&self, blob: &str) -> StoreResult<Option<KnownFile>> {
        let row = self
            .db()
            .query_row(
                "SELECT file, chat_id, sender, at FROM files WHERE blob = ?1",
                [blob],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                },
            )
            .optional()?;
        Ok(row.and_then(|(file, chat, sender, at)| {
            Some(KnownFile {
                file: serde_json::from_str(&file).ok()?,
                chat,
                sender,
                at,
            })
        }))
    }

    /// Where a file gone from the server was uploaded again, if it was.
    pub fn moved(&self, blob: &str) -> StoreResult<Option<String>> {
        self.db()
            .query_row(
                "SELECT again FROM file_moves WHERE blob = ?1",
                [blob],
                |r| r.get(0),
            )
            .optional()
    }

    /// When this device last asked for a file, and how many times.
    pub fn asked(&self, blob: &str) -> StoreResult<Option<(i64, u32)>> {
        self.db()
            .query_row(
                "SELECT at, times FROM file_asks WHERE blob = ?1",
                [blob],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
    }

    pub fn note_asked(&self, blob: &str, at: i64) -> StoreResult<()> {
        self.db().execute(
            "INSERT INTO file_asks (blob, at, times) VALUES (?1, ?2, 1) \
             ON CONFLICT(blob) DO UPDATE SET at = ?2, times = times + 1",
            params![blob, at],
        )?;
        Ok(())
    }
}

/// A message with a file, for the tests.
#[cfg(test)]
fn file_message(blob: &str) -> Content {
    Content::new(Body::File {
        file: FileRef {
            blob: blob.into(),
            key: vec![1; 32],
            name: "a.txt".into(),
            size: 3,
            mime: "text/plain".into(),
            deflate: false,
        },
        caption: String::new(),
        forwarded_from: None,
    })
}

#[cfg(not(target_arch = "wasm32"))]
pub use keep::Keep;

#[cfg(not(target_arch = "wasm32"))]
mod keep {
    use std::collections::{BTreeMap, HashMap};
    use std::fs::File;
    use std::io::{Read, Seek, SeekFrom};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    /// The encrypted copy of every file this computer sent or received,
    /// one file per blob in a folder, and the monthly backup.
    #[derive(Clone)]
    pub struct Keep {
        inner: Arc<Inner>,
    }

    struct Inner {
        dir: PathBuf,
        backup: Mutex<Option<PathBuf>>,
        /// Where each blob is inside the archives of the backup folder:
        /// archive, offset, size. Read once, again after each backup.
        index: Mutex<Option<Index>>,
    }

    /// Where each blob is inside the archives: archive, offset, size.
    type Index = HashMap<String, (PathBuf, u64, u64)>;

    /// Name of a month's archive in the backup folder.
    fn archive_name(month: &str) -> String {
        format!("Trillo file {month}.tar")
    }

    fn month_of(at_ms: i64) -> String {
        trillo_protocol::api::usage_month(at_ms)
    }

    /// A blob id from the server: letters, digits, `_` and `-` only (it
    /// becomes a file name).
    fn safe(blob: &str) -> bool {
        !blob.is_empty()
            && blob.len() <= 100
            && blob
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    }

    impl Keep {
        pub fn new(dir: PathBuf) -> std::io::Result<Self> {
            std::fs::create_dir_all(&dir)?;
            Ok(Self {
                inner: Arc::new(Inner {
                    dir,
                    backup: Mutex::new(None),
                    index: Mutex::new(None),
                }),
            })
        }

        /// The folder of the monthly archives (`None`: no backup).
        pub fn set_backup(&self, folder: Option<PathBuf>) {
            *self.inner.backup.lock().unwrap() = folder;
            *self.inner.index.lock().unwrap() = None;
        }

        pub fn backup(&self) -> Option<PathBuf> {
            self.inner.backup.lock().unwrap().clone()
        }

        fn path(&self, blob: &str) -> Option<PathBuf> {
            safe(blob).then(|| self.inner.dir.join(blob))
        }

        pub fn has(&self, blob: &str) -> bool {
            self.path(blob).is_some_and(|p| p.is_file())
        }

        /// The encrypted bytes of a file: kept here, or in the backup.
        pub fn get(&self, blob: &str) -> Option<Vec<u8>> {
            if let Some(bytes) = self.path(blob).and_then(|p| std::fs::read(p).ok()) {
                return Some(bytes);
            }
            let bytes = self.in_backup(blob)?;
            // Found in the backup: kept here again.
            self.put(blob, &bytes);
            Some(bytes)
        }

        pub fn put(&self, blob: &str, sealed: &[u8]) {
            let Some(path) = self.path(blob) else { return };
            let tmp = path.with_extension("part");
            let written = std::fs::write(&tmp, sealed).and_then(|()| std::fs::rename(&tmp, &path));
            if let Err(e) = written {
                tracing::warn!("copia del file non salvata: {e}");
            }
        }

        fn in_backup(&self, blob: &str) -> Option<Vec<u8>> {
            let folder = self.backup()?;
            let mut index = self.inner.index.lock().unwrap();
            let index = index.get_or_insert_with(|| read_index(&folder));
            let (archive, offset, size) = index.get(blob)?.clone();
            let mut f = File::open(archive).ok()?;
            f.seek(SeekFrom::Start(offset)).ok()?;
            let mut bytes = vec![0; size as usize];
            f.read_exact(&mut bytes).ok()?;
            Some(bytes)
        }

        /// Writes the archive of each month over whose files changed since
        /// the last time (kept files only; `files`: blob and message time).
        /// The month going on waits for its end: its files are still on the
        /// server, and a cloud folder would upload the whole archive again
        /// at every change. Returns how many archives were written.
        pub fn back_up(&self, files: &[(String, i64)]) -> std::io::Result<u32> {
            self.back_up_before(files, &month_of(crate::time::now_ms()))
        }

        fn back_up_before(&self, files: &[(String, i64)], current: &str) -> std::io::Result<u32> {
            let Some(folder) = self.backup() else {
                return Ok(0);
            };
            std::fs::create_dir_all(&folder)?;
            let mut months: BTreeMap<String, Vec<&str>> = BTreeMap::new();
            for (blob, at) in files {
                let month = month_of(*at);
                if month.as_str() < current && self.has(blob) {
                    months.entry(month).or_default().push(blob);
                }
            }
            let state_path = self.inner.dir.join("backup.json");
            let mut state: HashMap<String, String> = std::fs::read(&state_path)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default();
            let mut written = 0;
            for (month, mut blobs) in months {
                blobs.sort_unstable();
                let mark = format!("{}|{}", folder.display(), fingerprint(&blobs));
                let archive = folder.join(archive_name(&month));
                if state.get(&month) == Some(&mark) && archive.is_file() {
                    continue;
                }
                self.write_archive(&archive, &blobs)?;
                state.insert(month, mark);
                written += 1;
                std::fs::write(&state_path, serde_json::to_vec(&state)?)?;
            }
            if written > 0 {
                *self.inner.index.lock().unwrap() = None;
            }
            Ok(written)
        }

        fn write_archive(&self, archive: &Path, blobs: &[&str]) -> std::io::Result<()> {
            let tmp = archive.with_extension("tar.part");
            {
                let mut tar = tar::Builder::new(File::create(&tmp)?);
                for blob in blobs {
                    let Some(path) = self.path(blob) else {
                        continue;
                    };
                    // Gone meanwhile: the next backup does without it.
                    let Ok(mut f) = File::open(&path) else {
                        continue;
                    };
                    tar.append_file(*blob, &mut f)?;
                }
                tar.into_inner()?.sync_all()?;
            }
            std::fs::rename(&tmp, archive)
        }
    }

    /// A short mark of a month's list of files.
    fn fingerprint(blobs: &[&str]) -> String {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        blobs.hash(&mut h);
        format!("{}-{:x}", blobs.len(), h.finish())
    }

    fn read_index(folder: &Path) -> Index {
        let mut index = HashMap::new();
        let Ok(dir) = std::fs::read_dir(folder) else {
            return index;
        };
        for entry in dir.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "tar") {
                continue;
            }
            let Ok(f) = File::open(&path) else { continue };
            let mut archive = tar::Archive::new(f);
            let Ok(entries) = archive.entries_with_seek() else {
                continue;
            };
            for e in entries.flatten() {
                let name = e
                    .path()
                    .ok()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if safe(&name) {
                    index.insert(name, (path.clone(), e.raw_file_position(), e.size()));
                }
            }
        }
        index
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn files_come_back_from_the_backup_folder() {
            let tmp = tempfile::tempdir().unwrap();
            let keep = Keep::new(tmp.path().join("file")).unwrap();
            let backup = tmp.path().join("Drive").join("Trillo");
            keep.set_backup(Some(backup.clone()));
            keep.put("b_1", b"uno cifrato");
            keep.put("b_2", &vec![9u8; 5000]);
            let dec = 1_765_000_000_000; // 2025-12
            let jan = 1_768_000_000_000; // 2026-01
            let files = vec![("b_1".to_string(), dec), ("b_2".to_string(), jan)];
            // In January only December is over.
            assert_eq!(keep.back_up_before(&files, "2026-01").unwrap(), 1);
            assert!(!backup.join("Trillo file 2026-01.tar").exists());
            assert_eq!(keep.back_up(&files).unwrap(), 1);
            // Nothing new: nothing written again.
            assert_eq!(keep.back_up(&files).unwrap(), 0);
            assert!(backup.join("Trillo file 2025-12.tar").is_file());

            // A new computer, the same synced folder.
            let other = Keep::new(tmp.path().join("nuovo")).unwrap();
            other.set_backup(Some(backup));
            assert!(!other.has("b_2"));
            assert_eq!(other.get("b_2").unwrap(), vec![9u8; 5000]);
            assert_eq!(other.get("b_1").unwrap(), b"uno cifrato");
            assert!(other.has("b_1"), "kept here again");
            assert!(other.get("b_3").is_none());
            assert!(other.get("../b_1").is_none());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_shrinks_is_squeezed() {
        let csv = "data;cliente;ore\n".repeat(500);
        let squeezed = squeeze("ore.csv", "text/csv", csv.as_bytes()).unwrap();
        assert!(squeezed.len() < csv.len() / 5);
        assert_eq!(unsqueeze(&squeezed).unwrap(), csv.as_bytes());
        // Photos are left alone, and so is what does not shrink.
        assert!(squeeze("foto.jpg", "image/jpeg", csv.as_bytes()).is_none());
        let mut x = 0x2545_f491_4f6c_dd1du64;
        let noise: Vec<u8> = (0..20_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 24) as u8
            })
            .collect();
        assert!(squeeze("dati.bin", "application/octet-stream", &noise).is_none());
    }

    #[test]
    fn files_of_messages_are_known_and_moves_remembered() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(&tmp.path().join("t.db")).unwrap();
        let m = file_message("b_x");
        store.register_files("c1", &m, "u1", 42).unwrap();
        let known = store.known_file("b_x").unwrap().unwrap();
        assert_eq!((known.chat.as_str(), known.at), ("c1", 42));
        assert_eq!(store.known_files().unwrap().len(), 1);
        let again = Content::new(Body::FileAgain {
            blob: "b_x".into(),
            again: "b_y".into(),
        });
        assert!(!store.apply("c1", &again, 7, "u2", 50, false).unwrap());
        assert_eq!(store.moved("b_x").unwrap().as_deref(), Some("b_y"));
        assert!(store.asked("b_x").unwrap().is_none());
        store.note_asked("b_x", 60).unwrap();
        store.note_asked("b_x", 70).unwrap();
        assert_eq!(store.asked("b_x").unwrap(), Some((70, 2)));
    }
}
