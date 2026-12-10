//! MLS groups for Trillo conversations (OpenMLS).
//!
//! One [`Mls`] instance belongs to one device. It keeps every secret (the
//! signature key, key packages, group states) in a local SQLite file, so a
//! restart resumes the conversations where they were.
//!
//! The server never sees plaintext: it stores and forwards the bytes this
//! module produces (key packages, commits, welcomes, application messages).
//!
//! Every group id is the server's chat id. A member is a *device*: its
//! credential identity is `"{user_id}:{device_id}"` (see [`Identity`]).
//!
//! Commits follow the server's rule "one commit per epoch": the caller sends
//! the commit returned by [`Mls::add_members`] or [`Mls::remove_members`], then
//! calls [`Mls::merge_pending`] if the server accepted it, or
//! [`Mls::discard_pending`] if it refused it (somebody else committed first).

use std::path::Path;

use openmls::prelude::{tls_codec::Deserialize as _, tls_codec::Serialize as _, *};
use openmls_basic_credential::SignatureKeyPair;
use openmls_rust_crypto::RustCrypto;
use openmls_sqlite_storage::{Codec, Connection, SqliteStorageProvider};

use crate::{CALL_KEY_LEN, derive_call_key};

/// The cipher suite of every Trillo group: X25519, AES-128-GCM, Ed25519.
pub const CIPHERSUITE: Ciphersuite = Ciphersuite::MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519;

/// How many past epochs keep their keys, so that a message sent just before a
/// membership change can still be read after it.
const MAX_PAST_EPOCHS: usize = 8;

/// Messages are padded to a multiple of this size, so that their length tells
/// the server little about their content.
const PADDING: usize = 64;

/// Exporter label of the call key (see [`Mls::call_key`]).
const CALL_EXPORTER_LABEL: &str = "trillo call";

/// Errors of the MLS layer. The text is for logs, not for the user.
#[derive(Debug, thiserror::Error)]
pub enum MlsError {
    /// The local database could not be opened or written.
    #[error("archivio locale: {0}")]
    Storage(String),
    /// The group is not known on this device.
    #[error("conversazione {0} sconosciuta su questo dispositivo")]
    UnknownGroup(String),
    /// Bytes that are not a valid MLS object of the expected kind.
    #[error("messaggio MLS non valido: {0}")]
    Invalid(String),
    /// Any other OpenMLS failure.
    #[error("MLS: {0}")]
    Protocol(String),
}

type Result<T> = std::result::Result<T, MlsError>;

fn storage<E: std::fmt::Debug>(e: E) -> MlsError {
    MlsError::Storage(format!("{e:?}"))
}
fn invalid<E: std::fmt::Debug>(e: E) -> MlsError {
    MlsError::Invalid(format!("{e:?}"))
}
fn protocol<E: std::fmt::Debug>(e: E) -> MlsError {
    MlsError::Protocol(format!("{e:?}"))
}

/// Who a group member is: one device of one user.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Identity {
    pub user_id: String,
    pub device_id: String,
}

impl Identity {
    pub fn new(user_id: impl Into<String>, device_id: impl Into<String>) -> Self {
        Self {
            user_id: user_id.into(),
            device_id: device_id.into(),
        }
    }

    fn to_bytes(&self) -> Vec<u8> {
        format!("{}:{}", self.user_id, self.device_id).into_bytes()
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let (user, device) = text.split_once(':')?;
        Some(Self::new(user, device))
    }

    fn from_credential(credential: &Credential) -> Option<Self> {
        let basic = BasicCredential::try_from(credential.clone()).ok()?;
        Self::from_bytes(basic.identity())
    }
}

/// Serialises OpenMLS' stored values as JSON.
#[derive(Default)]
struct JsonCodec;

impl Codec for JsonCodec {
    type Error = serde_json::Error;

    fn to_vec<T: serde::Serialize>(value: &T) -> std::result::Result<Vec<u8>, Self::Error> {
        serde_json::to_vec(value)
    }

    fn from_slice<T: serde::de::DeserializeOwned>(
        slice: &[u8],
    ) -> std::result::Result<T, Self::Error> {
        serde_json::from_slice(slice)
    }
}

/// RustCrypto for the primitives, SQLite for the state.
struct Provider {
    crypto: RustCrypto,
    storage: SqliteStorageProvider<JsonCodec, Connection>,
}

impl OpenMlsProvider for Provider {
    type CryptoProvider = RustCrypto;
    type RandProvider = RustCrypto;
    type StorageProvider = SqliteStorageProvider<JsonCodec, Connection>;

    fn storage(&self) -> &Self::StorageProvider {
        &self.storage
    }
    fn crypto(&self) -> &Self::CryptoProvider {
        &self.crypto
    }
    fn rand(&self) -> &Self::RandProvider {
        &self.crypto
    }
}

/// A commit ready to be sent to the server.
#[derive(Debug, Clone)]
pub struct Commit {
    /// The commit, for every current member.
    pub commit: Vec<u8>,
    /// The welcome, for the devices being added (if any).
    pub welcome: Option<Vec<u8>>,
    /// The epoch the commit was built on: the server accepts it only if this
    /// is still the group's epoch.
    pub epoch: u64,
}

/// A key package of another device, as claimed from the server.
#[derive(Debug, Clone)]
pub struct ClaimedKeyPackage {
    pub identity: Identity,
    pub key_package: Vec<u8>,
}

/// What an incoming group message turned out to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    /// Content sent by a member.
    Application { sender: Identity, data: Vec<u8> },
    /// A membership change, already applied.
    Commit {
        sender: Identity,
        epoch: u64,
        added: Vec<Identity>,
        removed: Vec<Identity>,
        /// This device was removed: the group is no longer usable.
        removed_me: bool,
    },
    /// A message that needs no action (for example a standalone proposal).
    Ignored,
}

/// The MLS state of one device.
pub struct Mls {
    provider: Provider,
    signer: SignatureKeyPair,
    credential: CredentialWithKey,
    identity: Identity,
}

impl Mls {
    /// Opens (or creates) the MLS state of `identity` in the SQLite file at
    /// `path`. The file holds secrets: keep it in the user's private folder.
    pub fn open(path: &Path, identity: Identity) -> Result<Self> {
        // One connection does everything: the browser's file system (OPFS)
        // allows a single connection per database.
        let mut db = Connection::open(path).map_err(storage)?;
        // In the browser SQLite has no shared memory for a write-ahead log.
        #[cfg(not(target_arch = "wasm32"))]
        db.pragma_update(None, "journal_mode", "WAL")
            .map_err(storage)?;
        {
            let mut setup = SqliteStorageProvider::<JsonCodec, &mut Connection>::new(&mut db);
            setup.run_migrations().map_err(storage)?;
        }
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS trillo_mls_identity (
                 id INTEGER PRIMARY KEY CHECK (id = 1),
                 identity BLOB NOT NULL,
                 public_key BLOB NOT NULL
             );",
        )
        .map_err(storage)?;

        let stored: Option<(Vec<u8>, Vec<u8>)> = db
            .query_row(
                "SELECT identity, public_key FROM trillo_mls_identity WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok();

        let signer = {
            let keys = SqliteStorageProvider::<JsonCodec, &Connection>::new(&db);
            match stored {
                Some((stored_identity, public_key)) => {
                    if stored_identity != identity.to_bytes() {
                        return Err(MlsError::Storage(
                            "l'archivio appartiene a un altro dispositivo".into(),
                        ));
                    }
                    SignatureKeyPair::read(&keys, &public_key, CIPHERSUITE.signature_algorithm())
                        .ok_or_else(|| MlsError::Storage("chiave di firma mancante".into()))?
                }
                None => {
                    let signer = SignatureKeyPair::new(CIPHERSUITE.signature_algorithm())
                        .map_err(protocol)?;
                    signer.store(&keys).map_err(storage)?;
                    db.execute(
                        "INSERT INTO trillo_mls_identity (id, identity, public_key) VALUES (1, ?1, ?2)",
                        (identity.to_bytes(), signer.to_public_vec()),
                    )
                    .map_err(storage)?;
                    signer
                }
            }
        };

        let provider = Provider {
            crypto: RustCrypto::default(),
            storage: SqliteStorageProvider::new(db),
        };

        let credential = CredentialWithKey {
            credential: BasicCredential::new(identity.to_bytes()).into(),
            signature_key: signer.to_public_vec().into(),
        };

        Ok(Self {
            provider,
            signer,
            credential,
            identity,
        })
    }

    /// This device.
    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    /// Creates `count` one-time key packages, plus a last-resort one if asked
    /// (the server hands that one out only when the others are used up).
    /// Returns them serialised, ready to upload.
    pub fn key_packages(&self, count: usize, last_resort: bool) -> Result<KeyPackages> {
        let build = |last: bool| -> Result<Vec<u8>> {
            let mut builder = KeyPackage::builder();
            if last {
                builder = builder.mark_as_last_resort();
            }
            let bundle = builder
                .build(
                    CIPHERSUITE,
                    &self.provider,
                    &self.signer,
                    self.credential.clone(),
                )
                .map_err(protocol)?;
            bundle
                .key_package()
                .tls_serialize_detached()
                .map_err(protocol)
        };
        Ok(KeyPackages {
            one_time: (0..count).map(|_| build(false)).collect::<Result<_>>()?,
            last_resort: if last_resort {
                Some(build(true)?)
            } else {
                None
            },
        })
    }

    /// Creates the group for a new chat, with this device as its only member.
    pub fn create_group(&self, group_id: &str) -> Result<()> {
        let config = MlsGroupCreateConfig::builder()
            .ciphersuite(CIPHERSUITE)
            .use_ratchet_tree_extension(true)
            .max_past_epochs(MAX_PAST_EPOCHS)
            .padding_size(PADDING)
            .build();
        MlsGroup::new_with_group_id(
            &self.provider,
            &self.signer,
            &config,
            GroupId::from_slice(group_id.as_bytes()),
            self.credential.clone(),
        )
        .map_err(protocol)?;
        Ok(())
    }

    /// Whether this device is in the group.
    pub fn has_group(&self, group_id: &str) -> Result<bool> {
        Ok(self.load_opt(group_id)?.is_some_and(|g| g.is_active()))
    }

    /// The current epoch of the group.
    pub fn epoch(&self, group_id: &str) -> Result<u64> {
        Ok(self.load(group_id)?.epoch().as_u64())
    }

    /// The devices in the group, this one included.
    pub fn members(&self, group_id: &str) -> Result<Vec<Identity>> {
        Ok(self
            .load(group_id)?
            .members()
            .filter_map(|m| Identity::from_credential(&m.credential))
            .collect())
    }

    /// Builds a commit that adds the given devices. Each key package must
    /// belong to the identity the server said it belongs to.
    pub fn add_members(&self, group_id: &str, packages: &[ClaimedKeyPackage]) -> Result<Commit> {
        let mut group = self.load(group_id)?;
        let mut key_packages = Vec::with_capacity(packages.len());
        for claimed in packages {
            let package = KeyPackageIn::tls_deserialize_exact(&claimed.key_package)
                .map_err(invalid)?
                .validate(self.provider.crypto(), ProtocolVersion::Mls10)
                .map_err(invalid)?;
            let owner = Identity::from_credential(package.leaf_node().credential());
            if owner.as_ref() != Some(&claimed.identity) {
                return Err(MlsError::Invalid(format!(
                    "il key package di {}:{} appartiene a {:?}",
                    claimed.identity.user_id, claimed.identity.device_id, owner
                )));
            }
            key_packages.push(package);
        }
        let epoch = group.epoch().as_u64();
        let (commit, welcome, _info) = group
            .add_members(&self.provider, &self.signer, &key_packages)
            .map_err(protocol)?;
        Ok(Commit {
            commit: commit.tls_serialize_detached().map_err(protocol)?,
            welcome: Some(welcome.tls_serialize_detached().map_err(protocol)?),
            epoch,
        })
    }

    /// Builds a commit that removes the given devices. Devices not in the
    /// group are skipped; if none is left this returns `Ok(None)`.
    pub fn remove_members(&self, group_id: &str, devices: &[Identity]) -> Result<Option<Commit>> {
        let mut group = self.load(group_id)?;
        let leaves: Vec<LeafNodeIndex> = group
            .members()
            .filter(|m| {
                Identity::from_credential(&m.credential).is_some_and(|id| devices.contains(&id))
            })
            .map(|m| m.index)
            .collect();
        if leaves.is_empty() {
            return Ok(None);
        }
        let epoch = group.epoch().as_u64();
        let (commit, welcome, _info) = group
            .remove_members(&self.provider, &self.signer, &leaves)
            .map_err(protocol)?;
        Ok(Some(Commit {
            commit: commit.tls_serialize_detached().map_err(protocol)?,
            welcome: welcome
                .map(|w| w.tls_serialize_detached().map_err(protocol))
                .transpose()?,
            epoch,
        }))
    }

    /// The server accepted our commit: move to the next epoch.
    pub fn merge_pending(&self, group_id: &str) -> Result<()> {
        let mut group = self.load(group_id)?;
        group.merge_pending_commit(&self.provider).map_err(protocol)
    }

    /// The server refused our commit: forget it and stay in this epoch.
    pub fn discard_pending(&self, group_id: &str) -> Result<()> {
        let mut group = self.load(group_id)?;
        group
            .clear_pending_commit(self.provider.storage())
            .map_err(storage)
    }

    /// Joins a group from a welcome. Returns the group (chat) id.
    pub fn join(&self, welcome: &[u8]) -> Result<String> {
        let message = MlsMessageIn::tls_deserialize_exact(welcome).map_err(invalid)?;
        let MlsMessageBodyIn::Welcome(welcome) = message.extract() else {
            return Err(MlsError::Invalid("non è un welcome".into()));
        };
        let config = MlsGroupJoinConfig::builder()
            .use_ratchet_tree_extension(true)
            .max_past_epochs(MAX_PAST_EPOCHS)
            .padding_size(PADDING)
            .build();
        let group = StagedWelcome::new_from_welcome(&self.provider, &config, welcome, None)
            .map_err(protocol)?
            .into_group(&self.provider)
            .map_err(protocol)?;
        String::from_utf8(group.group_id().as_slice().to_vec()).map_err(invalid)
    }

    /// Encrypts content for every member of the group.
    pub fn encrypt(&self, group_id: &str, data: &[u8]) -> Result<Vec<u8>> {
        let mut group = self.load(group_id)?;
        let message = group
            .create_message(&self.provider, &self.signer, data)
            .map_err(protocol)?;
        message.tls_serialize_detached().map_err(protocol)
    }

    /// Reads a message (application or commit) that another member sent.
    pub fn process(&self, group_id: &str, message: &[u8]) -> Result<Incoming> {
        let mut group = self.load(group_id)?;
        let message = MlsMessageIn::tls_deserialize_exact(message)
            .map_err(invalid)?
            .try_into_protocol_message()
            .map_err(invalid)?;
        let processed = group
            .process_message(&self.provider, message)
            .map_err(protocol)?;
        let sender = Identity::from_credential(processed.credential())
            .ok_or_else(|| MlsError::Invalid("mittente senza identità".into()))?;
        match processed.into_content() {
            ProcessedMessageContent::ApplicationMessage(app) => Ok(Incoming::Application {
                sender,
                data: app.into_bytes(),
            }),
            ProcessedMessageContent::StagedCommitMessage(staged) => {
                let added = staged
                    .add_proposals()
                    .filter_map(|p| {
                        Identity::from_credential(
                            p.add_proposal().key_package().leaf_node().credential(),
                        )
                    })
                    .collect();
                let removed = staged
                    .remove_proposals()
                    .filter_map(|p| {
                        group
                            .member(p.remove_proposal().removed())
                            .and_then(Identity::from_credential)
                    })
                    .collect();
                let removed_me = staged.self_removed();
                group
                    .merge_staged_commit(&self.provider, *staged)
                    .map_err(protocol)?;
                Ok(Incoming::Commit {
                    sender,
                    epoch: group.epoch().as_u64(),
                    added,
                    removed,
                    removed_me,
                })
            }
            _ => Ok(Incoming::Ignored),
        }
    }

    /// The key of the group's calls in this epoch: everyone in the group
    /// derives the same one, and it changes whenever the membership changes.
    pub fn call_key(&self, group_id: &str, room: &str) -> Result<[u8; CALL_KEY_LEN]> {
        let secret = self
            .load(group_id)?
            .export_secret(
                self.provider.crypto(),
                CALL_EXPORTER_LABEL,
                room.as_bytes(),
                32,
            )
            .map_err(protocol)?;
        Ok(derive_call_key(&secret, room))
    }

    /// Forgets a group (after leaving it or being removed).
    pub fn delete_group(&self, group_id: &str) -> Result<()> {
        if let Some(mut group) = self.load_opt(group_id)? {
            group.delete(self.provider.storage()).map_err(storage)?;
        }
        Ok(())
    }

    fn load_opt(&self, group_id: &str) -> Result<Option<MlsGroup>> {
        MlsGroup::load(
            self.provider.storage(),
            &GroupId::from_slice(group_id.as_bytes()),
        )
        .map_err(storage)
    }

    fn load(&self, group_id: &str) -> Result<MlsGroup> {
        self.load_opt(group_id)?
            .ok_or_else(|| MlsError::UnknownGroup(group_id.to_owned()))
    }
}

/// Serialised key packages, ready to upload.
#[derive(Debug, Clone)]
pub struct KeyPackages {
    pub one_time: Vec<Vec<u8>>,
    pub last_resort: Option<Vec<u8>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Device {
        _dir: tempfile::TempDir,
        mls: Mls,
    }

    fn device(user: &str, device: &str) -> Device {
        let dir = tempfile::tempdir().unwrap();
        let mls = Mls::open(&dir.path().join("mls.db"), Identity::new(user, device)).unwrap();
        Device { _dir: dir, mls }
    }

    fn claim(d: &Device) -> ClaimedKeyPackage {
        ClaimedKeyPackage {
            identity: d.mls.identity().clone(),
            key_package: d.mls.key_packages(1, false).unwrap().one_time.remove(0),
        }
    }

    #[test]
    fn two_devices_talk_and_agree_on_the_call_key() {
        let anna = device("anna", "pc");
        let bruno = device("bruno", "pc");

        anna.mls.create_group("chat1").unwrap();
        let commit = anna.mls.add_members("chat1", &[claim(&bruno)]).unwrap();
        assert_eq!(commit.epoch, 0);
        anna.mls.merge_pending("chat1").unwrap();

        let chat = bruno.mls.join(&commit.welcome.unwrap()).unwrap();
        assert_eq!(chat, "chat1");
        assert_eq!(anna.mls.epoch("chat1").unwrap(), 1);
        assert_eq!(bruno.mls.epoch("chat1").unwrap(), 1);

        let wire = anna.mls.encrypt("chat1", b"ciao Bruno").unwrap();
        assert!(!wire.windows(10).any(|w| w == b"ciao Bruno"));
        assert_eq!(
            bruno.mls.process("chat1", &wire).unwrap(),
            Incoming::Application {
                sender: Identity::new("anna", "pc"),
                data: b"ciao Bruno".to_vec()
            }
        );

        let reply = bruno.mls.encrypt("chat1", b"ciao Anna").unwrap();
        assert!(matches!(
            anna.mls.process("chat1", &reply).unwrap(),
            Incoming::Application { data, .. } if data == b"ciao Anna"
        ));

        assert_eq!(
            anna.mls.call_key("chat1", "chat1").unwrap(),
            bruno.mls.call_key("chat1", "chat1").unwrap()
        );
    }

    #[test]
    fn adding_and_removing_changes_epoch_and_key() {
        let anna = device("anna", "pc");
        let bruno = device("bruno", "pc");
        let carla = device("carla", "portatile");

        anna.mls.create_group("g").unwrap();
        let c1 = anna.mls.add_members("g", &[claim(&bruno)]).unwrap();
        anna.mls.merge_pending("g").unwrap();
        bruno.mls.join(&c1.welcome.unwrap()).unwrap();
        let key_before = bruno.mls.call_key("g", "g").unwrap();

        // Bruno adds Carla; Anna processes the commit.
        let c2 = bruno.mls.add_members("g", &[claim(&carla)]).unwrap();
        bruno.mls.merge_pending("g").unwrap();
        carla.mls.join(&c2.welcome.unwrap()).unwrap();
        match anna.mls.process("g", &c2.commit).unwrap() {
            Incoming::Commit { added, epoch, .. } => {
                assert_eq!(added, vec![Identity::new("carla", "portatile")]);
                assert_eq!(epoch, 2);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(anna.mls.members("g").unwrap().len(), 3);
        assert_ne!(key_before, anna.mls.call_key("g", "g").unwrap());

        // Anna removes Bruno; Carla processes it and Bruno learns it.
        let c3 = anna
            .mls
            .remove_members("g", &[Identity::new("bruno", "pc")])
            .unwrap()
            .unwrap();
        anna.mls.merge_pending("g").unwrap();
        match carla.mls.process("g", &c3.commit).unwrap() {
            Incoming::Commit {
                removed,
                removed_me,
                ..
            } => {
                assert_eq!(removed, vec![Identity::new("bruno", "pc")]);
                assert!(!removed_me);
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            bruno.mls.process("g", &c3.commit).unwrap(),
            Incoming::Commit {
                removed_me: true,
                ..
            }
        ));

        let secret = anna.mls.encrypt("g", b"solo noi due").unwrap();
        assert!(matches!(
            carla.mls.process("g", &secret).unwrap(),
            Incoming::Application { .. }
        ));
        assert!(bruno.mls.process("g", &secret).is_err());
    }

    #[test]
    fn refused_commit_is_discarded() {
        let anna = device("anna", "pc");
        let bruno = device("bruno", "pc");
        anna.mls.create_group("g").unwrap();
        anna.mls.add_members("g", &[claim(&bruno)]).unwrap();
        anna.mls.discard_pending("g").unwrap();
        assert_eq!(anna.mls.epoch("g").unwrap(), 0);
        assert_eq!(anna.mls.members("g").unwrap().len(), 1);
    }

    #[test]
    fn key_package_of_the_wrong_device_is_rejected() {
        let anna = device("anna", "pc");
        let bruno = device("bruno", "pc");
        anna.mls.create_group("g").unwrap();
        let mut forged = claim(&bruno);
        forged.identity = Identity::new("carla", "pc");
        assert!(matches!(
            anna.mls.add_members("g", &[forged]),
            Err(MlsError::Invalid(_))
        ));
    }

    #[test]
    fn state_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mls.db");
        let bruno = device("bruno", "pc");
        let welcome = {
            let anna = Mls::open(&path, Identity::new("anna", "pc")).unwrap();
            anna.create_group("g").unwrap();
            let c = anna.add_members("g", &[claim(&bruno)]).unwrap();
            anna.merge_pending("g").unwrap();
            c.welcome.unwrap()
        };
        bruno.mls.join(&welcome).unwrap();

        let anna = Mls::open(&path, Identity::new("anna", "pc")).unwrap();
        let wire = anna.encrypt("g", b"dopo il riavvio").unwrap();
        assert!(matches!(
            bruno.mls.process("g", &wire).unwrap(),
            Incoming::Application { .. }
        ));
        assert!(Mls::open(&path, Identity::new("altro", "pc")).is_err());
    }
}
