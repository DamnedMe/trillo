//! Automatic updates (ADR 010). CI uploads each installer and then the
//! signed manifest; devices read the manifest, check the signature
//! themselves and download the installer for their system.
//!
//! Uploads are proven with the same key that signs the manifest, so only
//! CI can publish. The installers live in `blob_chunks` like the chat files,
//! as `u_{sha256}`; a new release removes the files of the previous one.

use trillo_update::{
    ANDROID_PLATFORM, MAX_FILE_SIZE, Manifest, PUBLISH_HEADER, Signed, UpdateFile,
    check_upload_proof, is_newer, is_sha256, parse_public_key, verify,
};
use worker::{Request, Response};

use futures_util::StreamExt;
use sha2::{Digest, Sha256};

use super::{
    ApiError, ApiResult, CHUNK, Chunks, Team, bad, hex, int, now_ms, ok_json, query, text,
};

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS update_files(
  sha256 TEXT PRIMARY KEY, size INTEGER NOT NULL, created_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS update_latest(
  id INTEGER PRIMARY KEY CHECK (id = 1), version TEXT NOT NULL,
  signed TEXT NOT NULL, published_at INTEGER NOT NULL);
";

fn blob_id(sha: &str) -> String {
    format!("u_{sha}")
}

impl Team {
    fn update_key(&self) -> ApiResult<ed25519_dalek::VerifyingKey> {
        let text = self
            .env
            .var("TRILLO_UPDATE_PUBKEY")
            .map(|v| v.to_string())
            .unwrap_or_default();
        // Empty, or the "none" CI writes when it has no key.
        if text.trim().len() != 64 {
            return Err(ApiError(
                503,
                "aggiornamenti non configurati su questo server",
            ));
        }
        parse_public_key(&text).map_err(|_| ApiError(500, "chiave degli aggiornamenti non valida"))
    }

    /// `PUT /api/v1/updates/files/{sha256}` from CI.
    pub(super) async fn upload_update_file(
        &self,
        req: &mut Request,
        sha: &str,
    ) -> ApiResult<Response> {
        if !is_sha256(sha) {
            return Err(bad("nome del file non valido"));
        }
        let key = self.update_key()?;
        let proof = req.headers().get(PUBLISH_HEADER)?.unwrap_or_default();
        if !check_upload_proof(&key, &proof, sha, now_ms()) {
            return Err(ApiError(401, "caricamento non autorizzato"));
        }
        // Read and stored a piece at a time, for the same reason files are
        // sent that way (see `stream_chunks`): a whole installer in memory
        // more than once does not fit in a Durable Object.
        let sql = self.sql();
        let id = blob_id(sha);
        let drop_chunks = || {
            sql.exec(
                "DELETE FROM blob_chunks WHERE blob_id = ?",
                vec![id.clone().into()],
            )
        };
        drop_chunks()?;
        let store = |idx: i64, data: &[u8]| {
            sql.exec(
                "INSERT INTO blob_chunks(blob_id, idx, data) VALUES (?, ?, ?)",
                vec![id.clone().into(), idx.into(), data.to_vec().into()],
            )
        };
        let mut body = req.stream()?;
        let mut hasher = Sha256::new();
        let mut pending: Vec<u8> = Vec::with_capacity(CHUNK);
        let (mut idx, mut size) = (0i64, 0usize);
        while let Some(part) = body.next().await {
            let part = part?;
            size += part.len();
            if size > MAX_FILE_SIZE {
                drop_chunks()?;
                return Err(ApiError(413, "installer troppo grande"));
            }
            hasher.update(&part);
            let mut rest = part.as_slice();
            while !rest.is_empty() {
                let take = (CHUNK - pending.len()).min(rest.len());
                pending.extend_from_slice(&rest[..take]);
                rest = &rest[take..];
                if pending.len() == CHUNK {
                    store(idx, &pending)?;
                    pending.clear();
                    idx += 1;
                }
            }
        }
        if !pending.is_empty() {
            store(idx, &pending)?;
        }
        if size == 0 {
            return Err(ApiError(413, "installer vuoto"));
        }
        if hex(&hasher.finalize()) != sha {
            drop_chunks()?;
            return Err(bad("il file non corrisponde al suo nome"));
        }
        sql.exec(
            "INSERT OR REPLACE INTO update_files(sha256, size, created_at) VALUES (?, ?, ?)",
            vec![sha.into(), (size as i64).into(), now_ms().into()],
        )?;
        Response::empty()
            .map(|r| r.with_status(204))
            .map_err(Into::into)
    }

    /// `POST /api/v1/updates` from CI: the signed manifest of a release
    /// whose installers are already uploaded.
    pub(super) fn publish_update(&self, signed: Signed) -> ApiResult<Response> {
        let manifest = verify(&signed, &self.update_key()?)
            .map_err(|_| ApiError(401, "firma dell'aggiornamento non valida"))?;
        let sql = self.sql();
        let current = query(
            &sql,
            "SELECT version FROM update_latest WHERE id = 1",
            vec![],
        )?;
        if let Some(row) = current.first() {
            let current = text(row, 0);
            if current != manifest.version && !is_newer(&manifest.version, &current) {
                return Err(ApiError(409, "c'è già una versione più nuova"));
            }
        }
        for f in &manifest.files {
            let rows = query(
                &sql,
                "SELECT size FROM update_files WHERE sha256 = ?",
                vec![f.sha256.clone().into()],
            )?;
            if rows.first().map(|r| int(r, 0)) != Some(f.size as i64) {
                return Err(bad("manca un installer della versione"));
            }
        }
        sql.exec(
            "INSERT OR REPLACE INTO update_latest(id, version, signed, published_at) VALUES (1, ?, ?, ?)",
            vec![
                manifest.version.clone().into(),
                serde_json::to_string(&signed).unwrap_or_default().into(),
                now_ms().into(),
            ],
        )?;
        // Files of older releases are no longer needed.
        let keep: Vec<&str> = manifest.files.iter().map(|f| f.sha256.as_str()).collect();
        for row in query(&sql, "SELECT sha256 FROM update_files", vec![])? {
            let sha = text(&row, 0);
            if !keep.contains(&sha.as_str()) {
                sql.exec(
                    "DELETE FROM blob_chunks WHERE blob_id = ?",
                    vec![blob_id(&sha).into()],
                )?;
                sql.exec(
                    "DELETE FROM update_files WHERE sha256 = ?",
                    vec![sha.into()],
                )?;
            }
        }
        Response::empty()
            .map(|r| r.with_status(204))
            .map_err(Into::into)
    }

    /// `GET /api/v1/updates`: the latest signed manifest, for devices.
    pub(super) fn latest_update(&self) -> ApiResult<Response> {
        let rows = query(
            &self.sql(),
            "SELECT signed FROM update_latest WHERE id = 1",
            vec![],
        )?;
        let Some(row) = rows.first() else {
            return Err(ApiError(404, "nessun aggiornamento pubblicato"));
        };
        let signed: Signed = serde_json::from_str(&text(row, 0))
            .map_err(|_| ApiError(500, "aggiornamento rovinato"))?;
        ok_json(&signed)
    }

    /// The Android app of the latest release, if it has one. The manifest
    /// is checked again: what a phone downloads is what CI signed.
    fn android_file(&self) -> ApiResult<Option<(Manifest, UpdateFile)>> {
        let rows = query(
            &self.sql(),
            "SELECT signed FROM update_latest WHERE id = 1",
            vec![],
        )?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let Ok(signed) = serde_json::from_str::<Signed>(&text(row, 0)) else {
            return Ok(None);
        };
        let Ok(manifest) = verify(&signed, &self.update_key()?) else {
            return Ok(None);
        };
        let file = manifest.file_for(ANDROID_PLATFORM).cloned();
        Ok(file.map(|file| (manifest, file)))
    }

    /// `GET /api/v1/app`: what the web app may offer to download. Public.
    pub(super) fn app_info(&self) -> ApiResult<Response> {
        let android = match self.android_file() {
            Ok(Some((manifest, file))) => Some(serde_json::json!({
                "version": manifest.version,
                "size": file.size,
            })),
            // No release yet, or no updates on this server: nothing to offer.
            _ => None,
        };
        ok_json(&serde_json::json!({ "android": android }))
    }

    /// `GET /api/v1/app/android`: the Android app, as a download. Public.
    pub(super) fn android_app(&self) -> ApiResult<Response> {
        let Some((_, file)) = self.android_file()? else {
            return Err(ApiError(404, "nessuna app per Android pubblicata"));
        };
        let mut res = self.update_file(&file.sha256)?;
        let headers = res.headers_mut();
        headers.set("content-type", "application/vnd.android.package-archive")?;
        headers.set("content-disposition", "attachment; filename=\"Trillo.apk\"")?;
        headers.set("cache-control", "no-store")?;
        Ok(res)
    }

    /// `GET /api/v1/updates/files/{sha256}`: an installer, for devices.
    pub(super) fn update_file(&self, sha: &str) -> ApiResult<Response> {
        if !is_sha256(sha) {
            return Err(bad("nome del file non valido"));
        }
        let Some(mut res) = self.stream_chunks(Chunks::Blob, &blob_id(sha))? else {
            return Err(ApiError(404, "installer non trovato"));
        };
        res.headers_mut()
            .set("content-type", "application/octet-stream")?;
        Ok(res)
    }
}
