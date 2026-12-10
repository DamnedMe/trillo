//! The self-test behind the diagnosis page.
//!
//! It runs the real pieces (the chat archive, MLS, file encryption) on
//! scratch files, so that a phone can be checked before anybody signs in
//! on it.

use std::path::Path;

use serde::Serialize;
use trillo_core::api::Api;
use trillo_core::store::Store;
use trillo_core::time::{Instant, now_ms};
use trillo_crypto::files::{decrypt_file, encrypt_file};
use trillo_crypto::mls::{ClaimedKeyPackage, Identity, Incoming, Mls};

#[derive(Serialize)]
pub struct Report {
    pub steps: Vec<Step>,
    /// How many times the self-test ran on this device: above 1, the
    /// browser kept the archive between visits.
    pub visits: Option<i64>,
    pub sqlite: Option<String>,
}

#[derive(Serialize)]
pub struct Step {
    /// A fixed name the page translates: `archive`, `counter`, `mls`,
    /// `files`, `server`.
    pub name: &'static str,
    pub ok: bool,
    pub ms: u32,
    /// The error, when it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn run(server: Option<&str>) -> Report {
    let mut report = Report {
        steps: Vec::new(),
        visits: None,
        sqlite: None,
    };
    step(&mut report, "archive", archive);
    let counted = step(&mut report, "counter", counter);
    if let Some((visits, sqlite)) = counted {
        report.visits = Some(visits);
        report.sqlite = Some(sqlite);
    }
    step(&mut report, "mls", mls);
    step(&mut report, "files", files);
    if let Some(server) = server {
        step(&mut report, "server", || {
            Api::new(server, None).health().map_err(text)
        });
    }
    report
}

fn step<T>(
    report: &mut Report,
    name: &'static str,
    run: impl FnOnce() -> Result<T, String>,
) -> Option<T> {
    let started = Instant::now();
    let outcome = run();
    let ms = started.elapsed().as_millis().min(u32::MAX as u128) as u32;
    let (value, error) = match outcome {
        Ok(value) => (Some(value), None),
        Err(error) => (None, Some(error)),
    };
    report.steps.push(Step {
        name,
        ok: error.is_none(),
        ms,
        error,
    });
    value
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// The chat archive opens and builds its tables.
fn archive() -> Result<(), String> {
    let store = Store::open(Path::new("/prova/archivio.db")).map_err(text)?;
    store.account().map_err(text)?;
    Ok(())
}

/// A row is added at every run and the rows are counted.
fn counter() -> Result<(i64, String), String> {
    let db = rusqlite::Connection::open("/prova/contatore.db").map_err(text)?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS visits (at INTEGER NOT NULL)")
        .map_err(text)?;
    db.execute("INSERT INTO visits (at) VALUES (?1)", [now_ms()])
        .map_err(text)?;
    let visits = db
        .query_row("SELECT count(*) FROM visits", [], |row| row.get(0))
        .map_err(text)?;
    let sqlite = db
        .query_row("SELECT sqlite_version()", [], |row| row.get(0))
        .map_err(text)?;
    Ok((visits, sqlite))
}

/// Two made-up devices form a group, one writes, the other reads, and
/// both derive the same call key.
fn mls() -> Result<(), String> {
    let anna = Mls::open(
        Path::new("/prova/anna.db"),
        Identity::new("anna", "telefono"),
    )
    .map_err(text)?;
    let bruno = Mls::open(
        Path::new("/prova/bruno.db"),
        Identity::new("bruno", "telefono"),
    )
    .map_err(text)?;
    let group = format!("prova-{}", now_ms());
    anna.create_group(&group).map_err(text)?;
    let package = bruno
        .key_packages(1, false)
        .map_err(text)?
        .one_time
        .pop()
        .ok_or("nessun key package")?;
    let commit = anna
        .add_members(
            &group,
            &[ClaimedKeyPackage {
                identity: bruno.identity().clone(),
                key_package: package,
            }],
        )
        .map_err(text)?;
    anna.merge_pending(&group).map_err(text)?;
    let welcome = commit.welcome.ok_or("nessun invito al gruppo")?;
    let joined = bruno.join(&welcome).map_err(text)?;
    if joined != group {
        return Err("il gruppo raggiunto non è quello creato".into());
    }
    let sealed = anna
        .encrypt(&group, "ciao dal telefono".as_bytes())
        .map_err(text)?;
    match bruno.process(&group, &sealed).map_err(text)? {
        Incoming::Application { data, .. } if data == "ciao dal telefono".as_bytes() => {}
        other => return Err(format!("messaggio inatteso: {other:?}")),
    }
    let room = "stanza";
    if anna.call_key(&group, room).map_err(text)? != bruno.call_key(&group, room).map_err(text)? {
        return Err("le chiavi di chiamata non coincidono".into());
    }
    anna.delete_group(&group).map_err(text)?;
    bruno.delete_group(&group).map_err(text)?;
    Ok(())
}

/// A file of 256 KB is sealed and opened again.
fn files() -> Result<(), String> {
    let mut plain = vec![0u8; 256 * 1024];
    getrandom::fill(&mut plain).map_err(text)?;
    let (key, sealed) = encrypt_file(&plain);
    let opened = decrypt_file(&key, &sealed).map_err(text)?;
    if opened != plain {
        return Err("il file riaperto è diverso".into());
    }
    Ok(())
}
