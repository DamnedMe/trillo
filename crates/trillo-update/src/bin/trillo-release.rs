//! The tool CI uses for releases (needs `TRILLO_UPDATE_SECRET`):
//!
//! ```text
//! trillo-release pubkey
//! trillo-release apk-fingerprint
//! trillo-release apk-key KEY.pk8 CERT.pem
//! trillo-release publish --server URL --version 0.2.0 [--notes TEXT]
//!     --file windows-x86_64=Trillo-Setup.exe --file linux-x86_64=Trillo-Setup
//! ```
//!
//! `pubkey` prints the public key to build into the app and the server;
//! `publish` uploads the installers, then the signed manifest. `apk-key`
//! writes the Android app's signing key and certificate, `apk-fingerprint`
//! prints the certificate's fingerprint for the server (see `apk.rs`).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use trillo_update::{
    MAX_FILE_SIZE, Manifest, PUBLISH_HEADER, UPDATE_FILES_PATH, UPDATES_PATH, UpdateFile,
    public_key_hex, sha256_hex, sign, signing_key, upload_proof, version,
};

fn main() -> Result<()> {
    let secret = std::env::var("TRILLO_UPDATE_SECRET").unwrap_or_default();
    if secret.trim().len() < 20 {
        bail!("TRILLO_UPDATE_SECRET manca o è troppo corto (almeno 20 caratteri)");
    }
    let key = signing_key(secret.trim());
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("pubkey") => {
            println!("{}", public_key_hex(&key));
            Ok(())
        }
        Some("publish") => publish(&key, &args[1..]),
        Some("apk-fingerprint") => {
            let app =
                trillo_update::apk::apk_identity(secret.trim()).map_err(anyhow::Error::msg)?;
            println!("{}", app.fingerprint);
            Ok(())
        }
        Some("apk-key") => {
            // apk-key KEY.pk8 CERT.pem: what `apksigner sign --key … --cert …` takes.
            let (Some(key_file), Some(cert_file)) = (args.get(1), args.get(2)) else {
                bail!("uso: trillo-release apk-key CHIAVE.pk8 CERTIFICATO.pem");
            };
            let app =
                trillo_update::apk::apk_identity(secret.trim()).map_err(anyhow::Error::msg)?;
            write_private(key_file, &app.key_pkcs8)?;
            std::fs::write(cert_file, &app.cert_pem)
                .with_context(|| format!("{cert_file} non scrivibile"))?;
            println!("{}", app.fingerprint);
            Ok(())
        }
        _ => bail!(
            "uso: trillo-release pubkey | apk-fingerprint | apk-key CHIAVE.pk8 CERTIFICATO.pem | publish --server URL --version X.Y.Z --file PIATTAFORMA=FILE…"
        ),
    }
}

fn publish(key: &ed25519_dalek::SigningKey, args: &[String]) -> Result<()> {
    let mut server = None;
    let mut ver = None;
    let mut notes = String::new();
    let mut files = vec![];
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .with_context(|| format!("{a} senza valore"))
        };
        match a.as_str() {
            "--server" => server = Some(value()?),
            "--version" => ver = Some(value()?),
            "--notes" => notes = value()?,
            "--file" => {
                let v = value()?;
                let (platform, path) = v.split_once('=').context("--file PIATTAFORMA=FILE")?;
                files.push((platform.to_string(), path.to_string()));
            }
            other => bail!("argomento sconosciuto: {other}"),
        }
    }
    let server = server.context("manca --server")?;
    let server = server.trim_end_matches('/');
    let ver = ver.context("manca --version")?;
    let ver = ver.trim_start_matches('v').to_string();
    if version(&ver).is_none() || files.is_empty() {
        bail!("servono una versione X.Y.Z e almeno un --file");
    }

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(600)))
        .build()
        .into();
    let mut listed = vec![];
    for (platform, path) in files {
        let bytes = std::fs::read(&path).with_context(|| format!("{path} non leggibile"))?;
        if bytes.len() > MAX_FILE_SIZE {
            bail!("{path} è troppo grande");
        }
        let sha = sha256_hex(&bytes);
        println!(
            "Carico {path} ({} MB) per {platform}…",
            bytes.len() / (1024 * 1024)
        );
        let mut res = agent
            .put(format!("{server}{UPDATE_FILES_PATH}/{sha}"))
            .header(PUBLISH_HEADER, upload_proof(key, &sha, now_ms()))
            .header("content-type", "application/octet-stream")
            .send(&bytes[..])
            .with_context(|| format!("caricamento di {path} non riuscito"))?;
        if !res.status().is_success() {
            bail!(
                "il server ha rifiutato {path}: {} {}",
                res.status(),
                reason(&mut res)
            );
        }
        listed.push(UpdateFile {
            platform,
            sha256: sha,
            size: bytes.len() as u64,
        });
    }

    let manifest = Manifest {
        version: ver.clone(),
        notes,
        published_ms: now_ms(),
        files: listed,
    };
    let mut res = agent
        .post(format!("{server}{UPDATES_PATH}"))
        .send_json(sign(&manifest, key))
        .context("pubblicazione non riuscita")?;
    if !res.status().is_success() {
        bail!(
            "il server ha rifiutato la versione {ver}: {} {}",
            res.status(),
            reason(&mut res)
        );
    }
    println!("Versione {ver} pubblicata: le app la scaricano entro qualche ora.");
    Ok(())
}

/// Writes a private key so that only this user can read it.
fn write_private(path: &str, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .with_context(|| format!("{path} non scrivibile"))
}

fn reason(res: &mut ureq::http::Response<ureq::Body>) -> String {
    res.body_mut().read_to_string().unwrap_or_default()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
