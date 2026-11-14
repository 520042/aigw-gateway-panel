use crate::RelayError;

/// Maximum unfinished SSE frame size, including ignored fields/comments.
/// CRLF is counted as one line delimiter. Completed frames do not accumulate.
pub const MAX_SSE_FRAME_BYTES: usize = 256 * 1024;

/// Incremental SSE data decoder. Handles arbitrary byte/UTF-8 boundaries, LF,
/// CRLF, lone CR, a leading UTF-8 BOM, comments and multi-line `data` fields.
/// Returned strings are the payloads, not parsed JSON. An upstream `[DONE]` is
/// returned verbatim; the decoder never synthesizes it or treats EOF as success.
/// `finish` rejects incomplete frames; the caller separately requires `[DONE]`.
pub struct SseDecoder {
    line: Vec<u8>,
    data: String,
    has_data: bool,
    frame_bytes: usize,
    skip_lf: bool,
    first_line: bool,
    failed: bool,
    finished: bool,
}

impl Default for SseDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl SseDecoder {
    pub fn new() -> Self {
        Self {
            line: Vec::new(),
            data: String::new(),
            has_data: false,
            frame_bytes: 0,
            skip_lf: false,
            first_line: true,
            failed: false,
            finished: false,
        }
    }

    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<String>, RelayError> {
        if self.failed || self.finished {
            return Err(RelayError::new("upstream_sse_decoder_closed", 502, false));
        }
        let result = self.push_inner(chunk);
        if result.is_err() {
            self.poison();
        }
        result
    }

    fn push_inner(&mut self, chunk: &[u8]) -> Result<Vec<String>, RelayError> {
        let mut events = Vec::new();
        for &byte in chunk {
            if self.skip_lf {
                self.skip_lf = false;
                if byte == b'\n' {
                    continue;
                }
            }
            self.frame_bytes += 1;
            if self.frame_bytes > MAX_SSE_FRAME_BYTES {
                return Err(RelayError::new("upstream_sse_frame_too_large", 502, false));
            }
            match byte {
                b'\r' => {
                    self.end_line(&mut events)?;
                    self.skip_lf = true;
                }
                b'\n' => self.end_line(&mut events)?,
                _ => self.line.push(byte),
            }
        }
        Ok(events)
    }

    fn end_line(&mut self, events: &mut Vec<String>) -> Result<(), RelayError> {
        let bytes = std::mem::take(&mut self.line);
        let mut line = std::str::from_utf8(&bytes)
            .map_err(|_| RelayError::new("upstream_sse_invalid_utf8", 502, false))?;
        if self.first_line {
            self.first_line = false;
            line = line.strip_prefix('\u{feff}').unwrap_or(line);
        }
        if line.is_empty() {
            if self.has_data {
                self.data.pop(); // SSE removes exactly the last appended newline.
                events.push(std::mem::take(&mut self.data));
            }
            self.has_data = false;
            self.frame_bytes = 0;
        } else if !line.starts_with(':') {
            let (field, value) = line.split_once(':').unwrap_or((line, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            if field == "data" {
                self.has_data = true;
                self.data.push_str(value);
                self.data.push('\n');
            }
            // event/id/retry and unrecognized fields are SSE metadata, not data.
        }
        // Reuse the line allocation without retaining an upstream frame forever.
        self.line = bytes;
        self.line.clear();
        Ok(())
    }

    pub fn finish(&mut self) -> Result<Vec<String>, RelayError> {
        if self.failed {
            return Err(RelayError::new("upstream_sse_decoder_closed", 502, false));
        }
        if self.finished {
            return Ok(Vec::new());
        }
        let error = if std::str::from_utf8(&self.line).is_err() {
            Some(RelayError::new("upstream_sse_invalid_utf8", 502, false))
        } else if !self.line.is_empty() || self.has_data {
            Some(RelayError::new("upstream_sse_truncated", 502, false))
        } else {
            None
        };
        if let Some(error) = error {
            self.poison();
            return Err(error);
        }
        self.finished = true;
        Ok(Vec::new())
    }

    fn poison(&mut self) {
        self.failed = true;
        self.line.clear();
        self.data.clear();
        self.has_data = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_byte_boundaries_preserve_utf8_crlf_comments_and_multiple_data_lines() {
        let wire = "\u{feff}:keepalive\r\nid: 12\r\nevent: completion\r\ndata: 你好\r\ndata: café\r\n\r\ndata: [DONE]\r\n\r\n".as_bytes();
        for split in 0..=wire.len() {
            let mut decoder = SseDecoder::new();
            let mut events = decoder.push(&wire[..split]).unwrap();
            events.extend(decoder.push(&wire[split..]).unwrap());
            events.extend(decoder.finish().unwrap());
            assert_eq!(events, ["你好\ncafé", "[DONE]"], "split={split}");
        }
        let mut decoder = SseDecoder::new();
        let mut events = vec![];
        for byte in wire {
            events.extend(decoder.push(&[*byte]).unwrap());
        }
        assert_eq!(events, ["你好\ncafé", "[DONE]"]);
        assert!(decoder.finish().unwrap().is_empty());
    }

    #[test]
    fn supports_all_line_endings_and_exact_sse_field_rules() {
        let mut decoder = SseDecoder::new();
        let wire = b": comment\n\ndata\r\rdata:  leading space\ndata:\ndata:third:colon\n\nunknown: ignored\r\n\r\nData: ignored\n\ndata: [DONE]\r\r";
        assert_eq!(
            decoder.push(wire).unwrap(),
            ["", " leading space\n\nthird:colon", "[DONE]"]
        );
        assert!(decoder.finish().unwrap().is_empty());
    }

    #[test]
    fn eof_never_invents_done_or_dispatches_partial_data() {
        let mut decoder = SseDecoder::new();
        assert_eq!(
            decoder.push(b"data: {\"choices\":[]}\n\n").unwrap(),
            ["{\"choices\":[]}"]
        );
        assert!(decoder.finish().unwrap().is_empty());
        assert!(decoder.finish().unwrap().is_empty());
        assert!(decoder.push(b"data: late\n\n").is_err());
        for wire in [
            b"data: incomplete".as_slice(),
            b"data: complete line\n",
            b"data: [DONE]\n",
            b"da",
        ] {
            let mut decoder = SseDecoder::new();
            assert!(decoder.push(wire).unwrap().is_empty());
            assert_eq!(decoder.finish().unwrap_err().code, "upstream_sse_truncated");
        }
        let mut empty = SseDecoder::new();
        assert!(empty.finish().unwrap().is_empty());
    }

    #[test]
    fn invalid_utf8_is_rejected_without_lossy_replacement() {
        for wire in [
            b"data: \xff\n\n".as_slice(),
            b": comment \xc3\n",
            b"id: \xff\n",
        ] {
            let mut decoder = SseDecoder::new();
            assert_eq!(
                decoder.push(wire).unwrap_err().code,
                "upstream_sse_invalid_utf8"
            );
            assert!(decoder.push(b"data: ok\n\n").is_err());
        }
        let mut decoder = SseDecoder::new();
        assert!(decoder.push(b"data: \xe4\xbd").unwrap().is_empty());
        assert_eq!(
            decoder.finish().unwrap_err().code,
            "upstream_sse_invalid_utf8"
        );
    }

    #[test]
    fn bounds_unterminated_lines_comments_and_aggregate_frames() {
        for prefix in [b"data:".as_slice(), b":comment", b"unknown:"] {
            let mut decoder = SseDecoder::new();
            decoder.push(prefix).unwrap();
            assert_eq!(
                decoder
                    .push(&vec![b'x'; MAX_SSE_FRAME_BYTES])
                    .unwrap_err()
                    .code,
                "upstream_sse_frame_too_large"
            );
        }
        for field in [b"data: x\n".as_slice(), b":x\n"] {
            let mut decoder = SseDecoder::new();
            let data = field.repeat(MAX_SSE_FRAME_BYTES / field.len() + 1);
            assert_eq!(
                decoder.push(&data).unwrap_err().code,
                "upstream_sse_frame_too_large"
            );
        }
        let mut decoder = SseDecoder::new();
        let wire = b"data: x\n\n".repeat(MAX_SSE_FRAME_BYTES / 9 + 1);
        assert_eq!(
            decoder.push(&wire).unwrap().len(),
            MAX_SSE_FRAME_BYTES / 9 + 1
        );
    }
}
