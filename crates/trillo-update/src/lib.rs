//! Automatic updates (ADR 010).
//!
//! CI signs each release with a key derived from the GitHub secret
//! `TRILLO_UPDATE_SECRET` and uploads it to the team's server. The app and
//! the server only know the public half, built in from
//! `TRILLO_UPDATE_PUBKEY`: a server that is taken over can refuse updates,
//! but cannot hand out a forged one.

#[cfg(feature = "cli")]
pub mod apk;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// `GET`: the latest signed manifest (devices). `POST`: publish one (CI).
pub const UPDATES_PATH: &str = "/api/v1/updates";
/// `/api/v1/updates/files/{sha256}`: `GET` for devices, `PUT` for CI.
pub const UPDATE_FILES_PATH: &str = "/api/v1/updates/files";
/// Proves that an upload comes from CI: `{timestamp_ms}.{signature}`.
pub const PUBLISH_HEADER: &str = "x-trillo-publish";
/// An installer is ~30 MB; this leaves room to grow.
pub const MAX_FILE_SIZE: usize = 90 * 1024 * 1024;
/// How far a publish signature may be from the server's clock.
pub const PUBLISH_WINDOW_MS: i64 = 10 * 60 * 1000;
/// The Android app's name in a manifest's files.
pub const ANDROID_PLATFORM: &str = "android";
/// The Android app's package (the same as `applicationId` in `android/app/build.gradle`).
pub const ANDROID_PACKAGE: &str = "app.trillo.android";
/// What is public about the phone apps, for the web app.
pub const APP_PATH: &str = "/api/v1/app";
/// The Android app itself, for a phone's browser to download.
pub const APP_ANDROID_PATH: &str = "/api/v1/app/android";
/// Where Android looks for a site's word on its apps.
pub const ASSET_LINKS_PATH: &str = "/.well-known/assetlinks.json";

/// What a release contains.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// "0.2.0", the version of the app inside.
    pub version: String,
    /// A few lines for the people updating.
    #[serde(default)]
    pub notes: String,
    pub published_ms: i64,
    /// One installer per system.
    pub files: Vec<UpdateFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateFile {
    /// "windows-x86_64", "linux-x86_64" or "android".
    pub platform: String,
    /// Hex SHA-256 of the installer: also its name on the server.
    pub sha256: String,
    pub size: u64,
}

impl Manifest {
    pub fn file_for(&self, platform: &str) -> Option<&UpdateFile> {
        self.files.iter().find(|f| f.platform == platform)
    }
}

/// A manifest with its signature, as the server keeps and hands it out.
/// The manifest stays a string so the signed bytes are exactly these.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Signed {
    pub manifest: String,
    pub signature: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum UpdateError {
    BadKey,
    BadSignature,
    BadManifest,
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::BadKey => "chiave degli aggiornamenti non valida",
            Self::BadSignature => "firma dell'aggiornamento non valida",
            Self::BadManifest => "descrizione dell'aggiornamento illeggibile",
        })
    }
}

impl std::error::Error for UpdateError {}

const MANIFEST_DOMAIN: &[u8] = b"trillo-update-manifest-v1\n";
const UPLOAD_DOMAIN: &[u8] = b"trillo-update-file-v1\n";

/// The signing key, from the CI secret.
pub fn signing_key(secret: &str) -> SigningKey {
    let seed: [u8; 32] = Sha256::new()
        .chain_update(b"trillo-update-key-v1\n")
        .chain_update(secret.as_bytes())
        .finalize()
        .into();
    SigningKey::from_bytes(&seed)
}

/// The public key as built into the app and the server (64 hex digits).
pub fn public_key_hex(key: &SigningKey) -> String {
    hex(key.verifying_key().as_bytes())
}

pub fn parse_public_key(text: &str) -> Result<VerifyingKey, UpdateError> {
    let bytes = unhex(text.trim()).ok_or(UpdateError::BadKey)?;
    let bytes: [u8; 32] = bytes.try_into().map_err(|_| UpdateError::BadKey)?;
    VerifyingKey::from_bytes(&bytes).map_err(|_| UpdateError::BadKey)
}

pub fn sign(manifest: &Manifest, key: &SigningKey) -> Signed {
    let text = serde_json::to_string(manifest).expect("a manifest always serializes");
    let signature = key.sign(&[MANIFEST_DOMAIN, text.as_bytes()].concat());
    Signed {
        manifest: text,
        signature: B64.encode(signature.to_bytes()),
    }
}

/// The manifest, if the signature is CI's.
pub fn verify(signed: &Signed, key: &VerifyingKey) -> Result<Manifest, UpdateError> {
    let signature = decode_signature(&signed.signature)?;
    key.verify(
        &[MANIFEST_DOMAIN, signed.manifest.as_bytes()].concat(),
        &signature,
    )
    .map_err(|_| UpdateError::BadSignature)?;
    let manifest: Manifest =
        serde_json::from_str(&signed.manifest).map_err(|_| UpdateError::BadManifest)?;
    if version(&manifest.version).is_none() || manifest.files.is_empty() {
        return Err(UpdateError::BadManifest);
    }
    Ok(manifest)
}

/// The `x-trillo-publish` value for uploading a file.
pub fn upload_proof(key: &SigningKey, sha256: &str, now_ms: i64) -> String {
    let signature = key.sign(&upload_message(sha256, now_ms));
    format!("{now_ms}.{}", B64.encode(signature.to_bytes()))
}

/// Whether an upload of `sha256` comes from CI, within the time window.
pub fn check_upload_proof(key: &VerifyingKey, proof: &str, sha256: &str, now_ms: i64) -> bool {
    let Some((at, sig)) = proof.split_once('.') else {
        return false;
    };
    let (Ok(at), Ok(sig)) = (at.parse::<i64>(), decode_signature(sig)) else {
        return false;
    };
    (now_ms - at).abs() <= PUBLISH_WINDOW_MS
        && key.verify(&upload_message(sha256, at), &sig).is_ok()
}

fn upload_message(sha256: &str, at: i64) -> Vec<u8> {
    [UPLOAD_DOMAIN, format!("{sha256}\n{at}").as_bytes()].concat()
}

fn decode_signature(text: &str) -> Result<Signature, UpdateError> {
    let bytes = B64.decode(text).map_err(|_| UpdateError::BadSignature)?;
    let bytes: [u8; 64] = bytes.try_into().map_err(|_| UpdateError::BadSignature)?;
    Ok(Signature::from_bytes(&bytes))
}

/// "1.2.3" as numbers; `None` for anything else.
pub fn version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.trim().trim_start_matches('v').split('.');
    let v = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(v)
}

/// Whether `candidate` is a later version than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (version(candidate), version(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// The platform name of this build, if updates exist for it.
pub fn this_platform() -> Option<&'static str> {
    if cfg!(all(windows, target_arch = "x86_64")) {
        Some("windows-x86_64")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("linux-x86_64")
    } else {
        None
    }
}

/// Whether a text is a certificate fingerprint as Android writes it:
/// 32 bytes in capital hex, with colons.
pub fn is_fingerprint(text: &str) -> bool {
    text.len() == 95
        && text.split(':').count() == 32
        && text.split(':').all(|pair| {
            pair.len() == 2
                && pair
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
        })
}

/// The site's word on the Android app (Digital Asset Links): the app
/// with this name and this signature may show the site as its own, and
/// open its links. Without it, Android shows Trillo inside a browser tab.
pub fn asset_links(fingerprint: &str) -> serde_json::Value {
    serde_json::json!([{
        "relation": ["delegate_permission/common.handle_all_urls"],
        "target": {
            "namespace": "android_app",
            "package_name": ANDROID_PACKAGE,
            "sha256_cert_fingerprints": [fingerprint],
        },
    }])
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Whether a name is a SHA-256 in hex (paths on the server).
pub fn is_sha256(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> Manifest {
        Manifest {
            version: "0.2.0".into(),
            notes: "Adesivi ed emoji".into(),
            published_ms: 1,
            files: vec![UpdateFile {
                platform: "linux-x86_64".into(),
                sha256: sha256_hex(b"setup"),
                size: 5,
            }],
        }
    }

    #[test]
    fn only_the_ci_key_signs() {
        let key = signing_key("segreto di prova abbastanza lungo");
        let public = parse_public_key(&public_key_hex(&key)).unwrap();
        let signed = sign(&manifest(), &key);
        assert_eq!(verify(&signed, &public).unwrap(), manifest());

        let mut forged = signed.clone();
        forged.manifest = forged.manifest.replace("0.2.0", "9.9.9");
        assert_eq!(verify(&forged, &public), Err(UpdateError::BadSignature));

        let other = signing_key("un altro segreto qualsiasi");
        assert_eq!(
            verify(&sign(&manifest(), &other), &public),
            Err(UpdateError::BadSignature)
        );
    }

    #[test]
    fn uploads_need_a_fresh_proof() {
        let key = signing_key("segreto di prova abbastanza lungo");
        let public = key.verifying_key();
        let sha = sha256_hex(b"setup");
        let proof = upload_proof(&key, &sha, 1_000_000);
        assert!(check_upload_proof(
            &public,
            &proof,
            &sha,
            1_000_000 + 60_000
        ));
        assert!(!check_upload_proof(
            &public,
            &proof,
            &sha,
            1_000_000 + PUBLISH_WINDOW_MS + 1
        ));
        assert!(!check_upload_proof(
            &public,
            &proof,
            &sha256_hex(b"altro"),
            1_000_000
        ));
        assert!(!check_upload_proof(&public, "rotto", &sha, 1_000_000));
    }

    #[test]
    fn versions() {
        assert!(is_newer("0.10.0", "0.9.3"));
        assert!(is_newer("v1.0.0", "0.99.99"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.2", "0.1.0"));
        assert!(is_sha256(&sha256_hex(b"x")));
        assert!(!is_sha256("../../etc"));
    }
}
