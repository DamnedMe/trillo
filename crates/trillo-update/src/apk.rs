//! The signing key of the Android app, from the same CI secret as the
//! updates.
//!
//! Android accepts a new version of an app only if it is signed by the
//! same certificate as the one installed, and the web app trusts the
//! Android app by that certificate's fingerprint (`assetlinks.json`). So
//! the key and the certificate must come out the same at every build: both
//! are derived from the secret, with nothing random and no clock, and are
//! never stored anywhere.

use std::str::FromStr;
use std::time::Duration;

use p256::ecdsa::{DerSignature, SigningKey};
use p256::pkcs8::{EncodePrivateKey, EncodePublicKey};
use sha2::{Digest, Sha256};
use x509_cert::Certificate;
use x509_cert::builder::{Builder, CertificateBuilder, Profile};
use x509_cert::der::asn1::UtcTime;
use x509_cert::der::{Encode, EncodePem, pem::LineEnding};
use x509_cert::name::Name;
use x509_cert::serial_number::SerialNumber;
use x509_cert::spki::SubjectPublicKeyInfoOwned;
use x509_cert::time::{Time, Validity};

/// 2026-01-01 00:00:00 UTC.
const VALID_FROM_S: u64 = 1_767_225_600;
/// 2049-12-31 23:59:59 UTC: the last year a certificate writes with two digits.
const VALID_TO_S: u64 = 2_524_607_999;

/// What `apksigner` needs, and what the server says about the app.
pub struct ApkIdentity {
    /// The private key, PKCS#8 DER (`apksigner sign --key`).
    pub key_pkcs8: Vec<u8>,
    /// The self-signed certificate, PEM (`apksigner sign --cert`).
    pub cert_pem: String,
    /// SHA-256 of the certificate, as `assetlinks.json` writes it: `AB:CD:…`.
    pub fingerprint: String,
}

/// The app's signing identity, from the CI secret. Always the same for the
/// same secret.
pub fn apk_identity(secret: &str) -> Result<ApkIdentity, String> {
    let key = apk_key(secret);
    let fail = |what: &str, e: &dyn std::fmt::Display| format!("{what}: {e}");

    let spki_der = key
        .verifying_key()
        .to_public_key_der()
        .map_err(|e| fail("chiave pubblica", &e))?;
    let spki = SubjectPublicKeyInfoOwned::try_from(spki_der.as_bytes())
        .map_err(|e| fail("chiave pubblica", &e))?;
    let time = |s: u64| {
        UtcTime::from_unix_duration(Duration::from_secs(s))
            .map(Time::UtcTime)
            .map_err(|e| fail("validità", &e))
    };
    let validity = Validity {
        not_before: time(VALID_FROM_S)?,
        not_after: time(VALID_TO_S)?,
    };
    let subject = Name::from_str("CN=Trillo").map_err(|e| fail("nome", &e))?;
    // No extensions: it certifies nothing but itself.
    let builder = CertificateBuilder::new(
        Profile::Manual { issuer: None },
        SerialNumber::from(1u32),
        validity,
        subject,
        spki,
        &key,
    )
    .map_err(|e| fail("certificato", &e))?;
    // ECDSA as RFC 6979 does it: the same signature every time.
    let cert: Certificate = builder
        .build::<DerSignature>()
        .map_err(|e| fail("firma del certificato", &e))?;

    let der = cert.to_der().map_err(|e| fail("certificato", &e))?;
    let fingerprint = Sha256::digest(&der)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":");
    Ok(ApkIdentity {
        key_pkcs8: key
            .to_pkcs8_der()
            .map_err(|e| fail("chiave privata", &e))?
            .as_bytes()
            .to_vec(),
        cert_pem: cert
            .to_pem(LineEnding::LF)
            .map_err(|e| fail("certificato", &e))?,
        fingerprint,
    })
}

/// A P-256 key from the secret. A hash is a valid key except once in 2^32
/// times or so: then the next one is taken.
fn apk_key(secret: &str) -> SigningKey {
    let mut round = 0u8;
    loop {
        let seed = Sha256::new()
            .chain_update(b"trillo-apk-key-v1\n")
            .chain_update([round])
            .chain_update(secret.as_bytes())
            .finalize();
        if let Ok(key) = SigningKey::from_slice(&seed) {
            return key;
        }
        round = round.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_secret_gives_the_same_app_identity() {
        let a = apk_identity("una frase segreta di prova, lunga").unwrap();
        let b = apk_identity("una frase segreta di prova, lunga").unwrap();
        assert_eq!(a.key_pkcs8, b.key_pkcs8);
        assert_eq!(a.cert_pem, b.cert_pem);
        assert_eq!(a.fingerprint, b.fingerprint);
        // 32 bytes, as `assetlinks.json` wants them.
        assert!(crate::is_fingerprint(&a.fingerprint));
        assert!(!crate::is_fingerprint("none"));
        assert!(!crate::is_fingerprint(&a.fingerprint.to_lowercase()));
        assert!(a.cert_pem.starts_with("-----BEGIN CERTIFICATE-----"));

        let other = apk_identity("un'altra frase segreta di prova").unwrap();
        assert_ne!(a.fingerprint, other.fingerprint);
    }

    #[test]
    fn the_app_key_is_not_the_update_key() {
        // Same secret, another label: knowing one key says nothing of the other.
        let secret = "una frase segreta di prova, lunga";
        let update = crate::signing_key(secret).to_bytes();
        let app = apk_key(secret).to_bytes();
        assert_ne!(update.as_slice(), app.as_slice());
    }
}
