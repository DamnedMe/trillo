//! How much of the free plans the team uses this month.
//!
//! LiveKit Cloud's free plan stops calls at 50 GB of data transfer (or
//! 5,000 participant minutes) a month and does not let the free plan read
//! its usage through its API. So each device reports, about once a minute
//! during a call, what it received from the call server, and this adds it
//! up per calendar month (UTC). A daily CI job reads the totals and warns
//! before the limit (see `.github/workflows/consumo.yml`).

use trillo_protocol::api::{
    CallUsageReport, MAX_USAGE_BYTES, MAX_USAGE_SECONDS, UsageTotals, usage_month as month_of,
};

use super::{ApiError, ApiResult, Team, constant_time_eq, int, now_ms, ok_json, query};
use worker::Response;

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS call_usage(
  month TEXT PRIMARY KEY, bytes INTEGER NOT NULL, seconds INTEGER NOT NULL);
";

impl Team {
    pub(super) fn add_call_usage(&self, report: CallUsageReport) -> ApiResult<Response> {
        let bytes = report.bytes.min(MAX_USAGE_BYTES) as i64;
        let seconds = report.seconds.min(MAX_USAGE_SECONDS) as i64;
        if bytes > 0 || seconds > 0 {
            self.sql().exec(
                "INSERT INTO call_usage(month, bytes, seconds) VALUES (?, ?, ?)
                 ON CONFLICT(month) DO UPDATE SET bytes = bytes + excluded.bytes,
                   seconds = seconds + excluded.seconds",
                vec![month_of(now_ms()).into(), bytes.into(), seconds.into()],
            )?;
        }
        Ok(Response::empty()?.with_status(204))
    }

    pub(super) fn usage_totals(&self, secret: &str) -> ApiResult<Response> {
        let expected = self
            .env
            .secret("TRILLO_TEAM_SECRET")
            .map(|s| s.to_string())
            .map_err(|_| ApiError(500, "server non configurato"))?;
        if !constant_time_eq(secret.as_bytes(), expected.as_bytes()) {
            return Err(ApiError(401, "codice del team non valido"));
        }
        let month = month_of(now_ms());
        let sql = self.sql();
        let rows = query(
            &sql,
            "SELECT bytes, seconds FROM call_usage WHERE month = ?",
            vec![month.clone().into()],
        )?;
        let (call_bytes, call_seconds) = rows
            .first()
            .map(|r| (int(r, 0).max(0) as u64, int(r, 1).max(0) as u64))
            .unwrap_or((0, 0));
        ok_json(&UsageTotals {
            month,
            call_bytes,
            call_seconds,
            storage_bytes: sql.database_size() as u64,
        })
    }
}
