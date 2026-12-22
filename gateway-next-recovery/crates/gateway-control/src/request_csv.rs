//! CSV export of the request log.
//!
//! The console's Activity page reads `/api/v1/requests` as JSON; an operator
//! auditing usage wants the same rows in a spreadsheet. The columns are the
//! allowlisted metadata the log already keeps (no messages, no URLs, no
//! credentials), in a fixed order so the header row is enough to map them.

use gateway_domain::RequestRecord;

/// Column order, also the header row. One table so a column cannot be added to
/// the header without a cell behind it — see `row`.
pub const COLUMNS: [&str; 20] = [
    "id",
    "created_at",
    "source_id",
    "model",
    "key_id",
    "status",
    "status_code",
    "error_code",
    "stream",
    "ttfb_ms",
    "duration_ms",
    "input_tokens",
    "output_tokens",
    "total_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "agent",
    "purpose",
    "cost_usd",
    "reasoning_tokens",
];

/// The whole file: header row plus one row per record, `\n` line endings.
///
/// `\n` rather than RFC 4180's `\r\n`: every spreadsheet that opens CSV accepts
/// it, and the file is also read by tools that would keep the `\r` in the last
/// cell.
pub fn render(records: &[RequestRecord]) -> String {
    let mut out = String::with_capacity(64 + records.len() * 160);
    out.push_str(&COLUMNS.join(","));
    out.push('\n');
    for record in records {
        out.push_str(&row(record));
        out.push('\n');
    }
    out
}

/// One record as one CSV line (no trailing newline). Unknown values are empty
/// cells, never `0`: "the upstream did not say" and "it said zero" are different
/// facts, the same distinction the JSON keeps with `Option`.
pub fn row(record: &RequestRecord) -> String {
    let number = |value: Option<u64>| value.map(|n| n.to_string()).unwrap_or_default();
    let text = |value: Option<&str>| cell(value.unwrap_or(""));
    let cells = [
        cell(&record.id),
        record.created_at.to_string(),
        cell(&record.source_id),
        cell(&record.model),
        text(record.key_id.as_deref()),
        cell(&record.status),
        record.status_code.to_string(),
        text(record.error_code.as_deref()),
        record.stream.to_string(),
        number(record.ttfb_ms),
        record.duration_ms.to_string(),
        number(record.usage.input_tokens),
        number(record.usage.output_tokens),
        number(record.usage.total_tokens),
        number(record.usage.cache_read_tokens),
        number(record.usage.cache_write_tokens),
        text(record.agent.as_deref()),
        text(record.purpose.as_deref()),
        record
            .cost_usd
            .map(|cost| format!("{cost:.6}"))
            .unwrap_or_default(),
        record
            .usage
            .reasoning_tokens
            .map(|tokens| tokens.to_string())
            .unwrap_or_default(),
    ];
    cells.join(",")
}

/// RFC 4180 quoting plus one guard Excel/WPS need: a cell that starts with
/// `=`, `+`, `-` or `@` is evaluated as a formula there, so it is prefixed with
/// an apostrophe. This is reachable from ordinary data, not only hostile data:
/// catalogue model ids really do start with `@` (`@preset/...`).
fn cell(value: &str) -> String {
    let guarded = if value.starts_with(|c| matches!(c, '=' | '+' | '-' | '@')) {
        format!("'{value}")
    } else {
        value.to_owned()
    };
    if guarded.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", guarded.replace('"', "\"\""))
    } else {
        guarded
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_domain::Usage;

    fn record(id: &str, model: &str) -> RequestRecord {
        RequestRecord {
            id: id.into(),
            source_id: "pc_a".into(),
            model: model.into(),
            key_id: None,
            status: "success".into(),
            status_code: 200,
            error_code: None,
            stream: true,
            ttfb_ms: Some(120),
            duration_ms: 900,
            usage: Usage {
                input_tokens: Some(10),
                output_tokens: Some(20),
                total_tokens: Some(30),
                ..Default::default()
            },
            agent: None,
            purpose: None,
            cost_usd: Some(0.0001),
            created_at: 1_700_000_000_000,
        }
    }

    #[test]
    fn header_and_every_row_have_the_same_number_of_cells() {
        let text = render(&[record("req_1", "m"), record("req_2", "m")]);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert_eq!(lines[0], COLUMNS.join(","));
        for line in &lines[1..] {
            assert_eq!(line.split(',').count(), COLUMNS.len(), "{line}");
        }
    }

    #[test]
    fn commas_quotes_and_newlines_are_rfc4180_escaped() {
        let mut row_record = record("req_1", "a,b\"c\nd");
        row_record.agent = Some("agent with space".into());
        let line = row(&row_record);
        // The model cell is quoted and its inner quote doubled.
        assert!(line.contains("\"a,b\"\"c\nd\""), "{line}");
        assert!(line.contains(",agent with space,"), "{line}");
        // A formula-shaped cell gets an apostrophe; a plain one does not.
        assert!(row(&record("req_x", "@preset/model")).contains("'@preset/model"));
        assert!(!row(&record("req_x", "plain/model")).contains("'plain"));
        assert!(row(&record("req_x", "=1+1")).contains("'=1+1"));
    }

    #[test]
    fn unknown_numbers_are_empty_cells_not_zero() {
        let mut unknown = record("req_1", "m");
        unknown.ttfb_ms = None;
        unknown.cost_usd = None;
        unknown.usage.output_tokens = None;
        let line = row(&unknown);
        let cells: Vec<&str> = line.split(',').collect();
        assert_eq!(cells[9], "", "ttfb_ms must be empty");
        assert_eq!(cells[12], "", "output_tokens must be empty");
        assert_eq!(cells[18], "", "cost_usd must be empty");
        assert_eq!(cells[19], "", "reasoning_tokens must be empty");
        // Known values stay as written.
        assert_eq!(cells[11], "10");
        assert_eq!(cells[17], "");
    }
}
