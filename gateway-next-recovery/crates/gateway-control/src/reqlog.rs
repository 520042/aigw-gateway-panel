//! Structured per-request log lines.
//!
//! One JSON object per line, written to stderr so the existing process logging
//! and any log shipper keep working. Only a fixed allowlist of fields is ever
//! emitted: no prompts, message bodies, upstream bodies, URLs with query
//! strings, or credential material — by construction, not by filtering.
//!
//! Records also carry the request id that the API response returns, so a user
//! can correlate a failure they saw with exactly one log line.

use serde_json::json;
use std::time::Instant;

/// What a completed request looked like, restricted to safe fields.
pub struct RequestLog<'a> {
    pub request_id: &'a str,
    /// HTTP method + normalized route template (never the raw path with ids).
    pub route: &'a str,
    pub method: &'a str,
    pub status: u16,
    /// Fixed gateway/upstream error code, never provider text.
    pub error_code: Option<&'a str>,
    /// Opaque client key id (or `None` for admin/self calls). Never the token.
    pub key_id: Option<&'a str>,
    /// Source id the call was routed to, when one was chosen.
    pub source_id: Option<&'a str>,
    pub model: Option<&'a str>,
    pub stream: Option<bool>,
    pub duration_ms: u64,
}

/// Emit one structured line. Kept as a function so tests can assert the exact
/// field set without capturing process stderr.
pub fn line(entry: &RequestLog<'_>) -> String {
    json!({
        "ts": now_rfc3339(),
        "level": if entry.status >= 500 { "error" } else if entry.status >= 400 { "warn" } else { "info" },
        "event": "request",
        "request_id": entry.request_id,
        "route": entry.route,
        "method": entry.method,
        "status": entry.status,
        "error_code": entry.error_code,
        "key_id": entry.key_id,
        "source_id": entry.source_id,
        "model": entry.model,
        "stream": entry.stream,
        "duration_ms": entry.duration_ms,
    })
    .to_string()
}

pub fn emit(entry: &RequestLog<'_>) {
    eprintln!("{}", line(entry));
}

/// Milliseconds since process start, for the `duration_ms` field of log lines
/// that are not tied to a `RequestRecord`.
pub struct Stopwatch(Instant);

impl Stopwatch {
    pub fn start() -> Self {
        Self(Instant::now())
    }
    pub fn elapsed_ms(&self) -> u64 {
        self.0.elapsed().as_millis() as u64
    }
}

/// Emit one structured line for a request rejected before any Journal existed
/// (routing/model/auth/validation failures).
///
/// Without this, exactly the calls a user is most likely to ask about — "why
/// did my request fail before it was forwarded?" — would have no correlated
/// log line. The request id reuses the one returned in the error body.
pub fn emit_rejected(
    request_id: &str,
    route: &str,
    method: &str,
    error: &crate::ApiError,
    duration_ms: u64,
    key_id: Option<&str>,
    model: Option<&str>,
) {
    if error.logged_by_journal {
        return;
    }
    emit(&RequestLog {
        request_id,
        route,
        method,
        status: error.status.as_u16(),
        error_code: Some(&error.body.error.code),
        key_id,
        source_id: None,
        model,
        stream: None,
        duration_ms,
    });
}

fn now_rfc3339() -> String {
    // No chrono dependency: format UTC from the system clock directly.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs();
    let millis = now.subsec_millis();
    let (year, month, day) = civil_from_days((secs / 86_400) as i64);
    let rem = secs % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Howard Hinnant's days-to-civil-date algorithm (public domain), so the log
/// timestamp needs no date library.
fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates_match_known_epochs() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_000), (2024, 10, 4));
    }

    #[test]
    fn line_contains_only_allowlisted_fields() {
        let text = line(&RequestLog {
            request_id: "req_1",
            route: "/v1/chat/completions",
            method: "POST",
            status: 200,
            error_code: None,
            key_id: Some("key_1"),
            source_id: Some("src_1"),
            model: Some("m"),
            stream: Some(true),
            duration_ms: 12,
        });
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        let mut keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            vec![
                "duration_ms",
                "error_code",
                "event",
                "key_id",
                "level",
                "method",
                "model",
                "request_id",
                "route",
                "source_id",
                "status",
                "stream",
                "ts"
            ]
        );
        assert_eq!(value["level"], "info");
        assert!(value["ts"].as_str().unwrap().ends_with('Z'));
    }

    #[test]
    fn severity_follows_status() {
        let base = |status| {
            line(&RequestLog {
                request_id: "r",
                route: "/v1/chat/completions",
                method: "POST",
                status,
                error_code: None,
                key_id: None,
                source_id: None,
                model: None,
                stream: None,
                duration_ms: 1,
            })
        };
        assert!(base(200).contains("\"level\":\"info\""));
        assert!(base(404).contains("\"level\":\"warn\""));
        assert!(base(502).contains("\"level\":\"error\""));
    }
}
