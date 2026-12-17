//! A JSON/JSONC document edited by key path, preserving everything else.
//!
//! The gateway writes a few keys into another application's config file when the
//! operator explicitly asks it to. Re-serialising the whole document would sort
//! the user's keys, drop their comments and reformat the file — a rewrite the
//! operator never agreed to. Magpie's own writers work the same way: each key is
//! set in place and the rest of the text is left byte-for-byte.
//!
//! This is not a general JSON implementation. It parses enough to locate a value,
//! replace it, or insert a missing member, and it treats `//` and `/* */`
//! comments as whitespace (JSONC). A document it cannot parse is refused rather
//! than guessed at.
use serde_json::Value;

#[derive(Debug, Clone)]
enum Node {
    Object {
        members: Vec<Member>,
        open: usize,
        close: usize,
    },
    Array {
        open: usize,
        close: usize,
    },
    Scalar {
        start: usize,
        end: usize,
    },
}

#[derive(Debug, Clone)]
struct Member {
    key: String,
    value: Node,
}

type ParseResult<T> = Result<T, String>;

impl Node {
    fn span(&self) -> (usize, usize) {
        match self {
            Node::Object { open, close, .. } | Node::Array { open, close } => (*open, close + 1),
            Node::Scalar { start, end } => (*start, *end),
        }
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    fn skip_trivia(&mut self) {
        loop {
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
            if self.bytes.get(self.pos) == Some(&b'/') {
                match self.bytes.get(self.pos + 1) {
                    Some(b'/') => {
                        while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
                            self.pos += 1;
                        }
                    }
                    Some(b'*') => {
                        self.pos += 2;
                        while self.pos + 1 < self.bytes.len()
                            && !(self.bytes[self.pos] == b'*' && self.bytes[self.pos + 1] == b'/')
                        {
                            self.pos += 1;
                        }
                        self.pos = (self.pos + 2).min(self.bytes.len());
                    }
                    _ => return,
                }
            } else {
                return;
            }
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_trivia();
        self.bytes.get(self.pos).copied()
    }

    fn value(&mut self) -> ParseResult<Node> {
        self.skip_trivia();
        match self.bytes.get(self.pos).copied() {
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b'"') => {
                let start = self.pos;
                self.string()?;
                Ok(Node::Scalar {
                    start,
                    end: self.pos,
                })
            }
            Some(_) => {
                let start = self.pos;
                while let Some(byte) = self.bytes.get(self.pos) {
                    if matches!(byte, b',' | b'}' | b']' | b'/') || byte.is_ascii_whitespace() {
                        break;
                    }
                    self.pos += 1;
                }
                if self.pos == start {
                    return Err("expected a value".into());
                }
                Ok(Node::Scalar {
                    start,
                    end: self.pos,
                })
            }
            None => Err("unexpected end of document".into()),
        }
    }

    fn string(&mut self) -> ParseResult<String> {
        if self.bytes.get(self.pos) != Some(&b'"') {
            return Err("expected a string".into());
        }
        self.pos += 1;
        let mut out = String::new();
        while let Some(byte) = self.bytes.get(self.pos).copied() {
            self.pos += 1;
            match byte {
                b'"' => return Ok(out),
                b'\\' => {
                    let escape = self
                        .bytes
                        .get(self.pos)
                        .copied()
                        .ok_or_else(|| "unterminated escape".to_owned())?;
                    self.pos += 1;
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hex = self
                                .bytes
                                .get(self.pos..self.pos + 4)
                                .ok_or_else(|| "truncated unicode escape".to_owned())?;
                            let hex = std::str::from_utf8(hex)
                                .map_err(|_| "invalid unicode escape".to_owned())?;
                            let code = u32::from_str_radix(hex, 16)
                                .map_err(|_| "invalid unicode escape".to_owned())?;
                            out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                            self.pos += 4;
                        }
                        other => return Err(format!("unsupported escape \\{other}")),
                    }
                }
                _ => out.push(byte as char),
            }
        }
        Err("unterminated string".into())
    }

    fn object(&mut self) -> ParseResult<Node> {
        let open = self.pos;
        self.pos += 1;
        let mut members = Vec::new();
        loop {
            match self.peek() {
                Some(b'}') => {
                    let close = self.pos;
                    self.pos += 1;
                    return Ok(Node::Object {
                        members,
                        open,
                        close,
                    });
                }
                Some(b'"') => {
                    let key = self.string()?;
                    self.skip_trivia();
                    if self.bytes.get(self.pos) != Some(&b':') {
                        return Err("expected ':'".into());
                    }
                    self.pos += 1;
                    let value = self.value()?;
                    members.push(Member { key, value });
                    self.skip_trivia();
                    match self.bytes.get(self.pos) {
                        Some(b',') => {
                            self.pos += 1;
                        }
                        Some(b'}') => {}
                        _ => return Err("expected ',' or '}'".into()),
                    }
                }
                Some(_) => return Err("expected a key".into()),
                None => return Err("unterminated object".into()),
            }
        }
    }

    fn array(&mut self) -> ParseResult<Node> {
        let open = self.pos;
        self.pos += 1;
        loop {
            match self.peek() {
                Some(b']') => {
                    let close = self.pos;
                    self.pos += 1;
                    return Ok(Node::Array { open, close });
                }
                Some(_) => {
                    self.value()?;
                    self.skip_trivia();
                    match self.bytes.get(self.pos) {
                        Some(b',') => {
                            self.pos += 1;
                        }
                        Some(b']') => {}
                        _ => return Err("expected ',' or ']'".into()),
                    }
                }
                None => return Err("unterminated array".into()),
            }
        }
    }
}

/// One document, parsed. Every operation returns new text rather than mutating,
/// because offsets change after each edit and the caller wants one atomic result.
#[derive(Debug, Clone)]
pub struct JsonDocument {
    root: Node,
}

impl JsonDocument {
    pub fn parse(text: &str) -> ParseResult<Self> {
        let mut parser = Parser::new(text);
        let root = parser.value()?;
        if !matches!(root, Node::Object { .. }) {
            return Err("the document's top level is not an object".into());
        }
        Ok(Self { root })
    }

    /// The raw text of the value at `path`, when it exists.
    pub fn get(&self, text: &str, path: &[&str]) -> Option<String> {
        self.locate(path)
            .map(|(start, end)| text[start..end].to_owned())
    }

    fn locate(&self, path: &[&str]) -> Option<(usize, usize)> {
        let mut node = &self.root;
        for part in path {
            let Node::Object { members, .. } = node else {
                return None;
            };
            node = &members.iter().find(|member| member.key == *part)?.value;
        }
        Some(node.span())
    }
}

/// The unit of one indentation level, read from the first indented line.
pub fn detect_indent(text: &str) -> String {
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.is_empty() {
            continue;
        }
        let width = line.len() - trimmed.len();
        if width > 0 {
            return line[..width].to_owned();
        }
        // The first non-empty line is not indented (the opening brace), so keep
        // looking for the first member's indentation.
        continue;
    }
    "  ".to_owned()
}

/// Pretty-print a value with `unit` per level, starting at `level`.
pub fn pretty(value: &Value, unit: &str, level: usize) -> String {
    let pad = |depth: usize| unit.repeat(depth);
    match value {
        Value::Object(map) => {
            if map.is_empty() {
                return "{}".to_owned();
            }
            let mut out = String::from("{\n");
            let mut first = true;
            for (key, child) in map {
                if !first {
                    out.push_str(",\n");
                }
                first = false;
                out.push_str(&pad(level + 1));
                out.push_str(&serde_json::to_string(key).unwrap_or_else(|_| "\"\"".into()));
                out.push_str(": ");
                out.push_str(&pretty(child, unit, level + 1));
            }
            out.push('\n');
            out.push_str(&pad(level));
            out.push('}');
            out
        }
        Value::Array(items) => {
            if items.is_empty() {
                return "[]".to_owned();
            }
            let mut out = String::from("[\n");
            for (index, child) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(",\n");
                }
                out.push_str(&pad(level + 1));
                out.push_str(&pretty(child, unit, level + 1));
            }
            out.push('\n');
            out.push_str(&pad(level));
            out.push(']');
            out
        }
        other => serde_json::to_string(other).unwrap_or_else(|_| "null".into()),
    }
}

/// Set one key path, returning the new document text.
///
/// The document is re-parsed on every call: a config file is small, and working
/// from fresh offsets is the only way to keep a multi-key apply correct.
pub fn set_path(text: &str, path: &[&str], value: &Value) -> ParseResult<String> {
    if path.is_empty() {
        return Err("empty key path".into());
    }
    let document = JsonDocument::parse(text)?;
    let unit = detect_indent(text);
    // Walk as deep as the document goes.
    let mut node = &document.root;
    let mut depth = 0usize;
    for part in &path[..path.len() - 1] {
        let Node::Object { members, .. } = node else {
            return Err("a key path runs through a non-object".into());
        };
        match members.iter().find(|member| member.key == *part) {
            Some(member) => {
                node = &member.value;
                depth += 1;
            }
            None => {
                // The rest of the chain does not exist: insert it whole, with the
                // key that is missing as the member and the tail as its value.
                let remaining = &path[depth..];
                let mut nested = value.clone();
                for key in remaining[1..].iter().rev() {
                    let mut map = serde_json::Map::new();
                    map.insert((*key).to_owned(), nested);
                    nested = Value::Object(map);
                }
                return insert_member(text, &document.root, &[], remaining[0], &nested, &unit);
            }
        }
    }
    let leaf = path[path.len() - 1];
    let Node::Object { members, .. } = node else {
        return Err("the parent of the key path is not an object".into());
    };
    match members.iter().find(|member| member.key == leaf) {
        Some(member) => {
            let (start, end) = member.value.span();
            let rendered = pretty(value, &unit, depth + 1);
            Ok(format!("{}{}{}", &text[..start], rendered, &text[end..]))
        }
        None => insert_member(
            text,
            &document.root,
            &path[..path.len() - 1],
            leaf,
            value,
            &unit,
        ),
    }
}

/// Insert `key: value` into the object at `parent_path`.
fn insert_member(
    text: &str,
    root: &Node,
    parent_path: &[&str],
    key: &str,
    value: &Value,
    unit: &str,
) -> ParseResult<String> {
    let mut node = root;
    for part in parent_path {
        let Node::Object { members, .. } = node else {
            return Err("the parent of the key path is not an object".into());
        };
        node = &members
            .iter()
            .find(|member| member.key == *part)
            .ok_or_else(|| "the parent of the key path does not exist".to_owned())?
            .value;
    }
    let Node::Object {
        members,
        open,
        close,
    } = node
    else {
        return Err("the parent of the key path is not an object".into());
    };
    let level = parent_path.len() + 1;
    let rendered = pretty(value, unit, level);
    let quoted = serde_json::to_string(key).unwrap_or_else(|_| "\"\"".into());
    if members.is_empty() {
        // `{}` or `{ /* comment */ }`: keep whatever sits between the braces as
        // leading trivia by inserting after the opening brace.
        let inner = &text[open + 1..*close];
        if inner.trim().is_empty() {
            let body = format!("\n{}{}: {}", unit.repeat(level), quoted, rendered);
            let closing = format!("\n{}", unit.repeat(level - 1));
            return Ok(format!(
                "{}{{{}{}}}{}",
                &text[..*open],
                body,
                closing,
                &text[*close + 1..]
            ));
        }
        return Err("the parent object is not empty but has no members".into());
    }
    // Does the last member already have a trailing comma?
    let last_end = members[members.len() - 1].value.span().1;
    let between = &text[last_end..*close];
    let trailing_comma = between.trim_start().starts_with(',');
    let separator = if trailing_comma { "" } else { "," };
    let insertion = format!(
        "{}\n{}{}: {}",
        separator,
        unit.repeat(level),
        quoted,
        rendered
    );
    // Put it after any trailing comment of the last member: insert right before
    // the closing brace, so comments above stay attached to their keys.
    let mut at = *close;
    while at > 0 && text.as_bytes()[at - 1].is_ascii_whitespace() {
        at -= 1;
    }
    Ok(format!("{}{}{}", &text[..at], insertion, &text[at..]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn replaces_one_value_and_keeps_the_rest_of_the_text() {
        let before = "{\n  // my own comment\n  \"a\": 1,\n  \"b\": {\"c\": true}\n}\n";
        let after = set_path(before, &["a"], &json!(2)).unwrap();
        assert_eq!(
            after,
            "{\n  // my own comment\n  \"a\": 2,\n  \"b\": {\"c\": true}\n}\n"
        );
        let after = set_path(&after, &["b", "c"], &json!(false)).unwrap();
        assert_eq!(
            after,
            "{\n  // my own comment\n  \"a\": 2,\n  \"b\": {\"c\": false}\n}\n"
        );
    }

    #[test]
    fn inserts_a_missing_member_with_the_documents_own_indentation() {
        let before = "{\n    \"a\": 1\n}\n";
        let after = set_path(before, &["b"], &json!("x")).unwrap();
        assert_eq!(after, "{\n    \"a\": 1,\n    \"b\": \"x\"\n}\n");
    }

    #[test]
    fn inserts_a_missing_intermediate_object_whole() {
        let before = "{\n  \"model\": \"m\"\n}\n";
        let after = set_path(
            before,
            &["provider", "magpie", "options"],
            &json!({"baseURL": "http://x/v1"}),
        )
        .unwrap();
        let parsed: Value = serde_json::from_str(&after).unwrap();
        assert_eq!(
            parsed,
            json!({"model": "m", "provider": {"magpie": {"options": {"baseURL": "http://x/v1"}}}})
        );
        // The user's own key is still first, and the file still ends with a newline.
        assert!(after.starts_with("{\n  \"model\": \"m\",\n  \"provider\""));
        assert!(after.ends_with("}\n"));
    }

    #[test]
    fn handles_an_empty_object_and_a_trailing_comma() {
        let after = set_path("{}", &["a"], &json!(1)).unwrap();
        assert_eq!(after, "{\n  \"a\": 1\n}");
        let after = set_path("{\n  \"a\": 1,\n}", &["b"], &json!(2)).unwrap();
        assert_eq!(after, "{\n  \"a\": 1,\n  \"b\": 2\n}");
    }

    #[test]
    fn a_document_this_parser_cannot_read_is_refused_rather_than_rewritten() {
        assert!(set_path("{not json", &["a"], &json!(1)).is_err());
        assert!(set_path("[1,2]", &["a"], &json!(1)).is_err());
        assert!(set_path("{\"a\": 1}", &["a", "b"], &json!(1)).is_err());
    }

    #[test]
    fn reads_a_value_so_a_preview_can_show_what_changes() {
        let document = JsonDocument::parse("{\"a\": {\"b\": [1, 2]}}").unwrap();
        assert_eq!(
            document.get("{\"a\": {\"b\": [1, 2]}}", &["a", "b"]),
            Some("[1, 2]".to_owned())
        );
        assert_eq!(document.get("{\"a\": {\"b\": [1, 2]}}", &["a", "c"]), None);
    }
}
