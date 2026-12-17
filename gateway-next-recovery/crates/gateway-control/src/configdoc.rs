//! The config files an agent plugin asks the gateway to edit.
//!
//! Four formats, each edited in place:
//!
//! * JSON / JSONC keeps comments and key order through [`crate::jsondoc`];
//! * TOML goes through `toml_edit`, so a file's own formatting survives a write —
//!   a key path's last part is a key in the table the earlier parts name, and an
//!   object becomes its own table, as the reference documents;
//! * YAML is edited line by line (no YAML crate is available offline): an
//!   existing key's value is replaced and its inline comment kept; a missing
//!   flat key is appended; a nested key is only written when its parents exist,
//!   and a new file is built from the patch. Anything this cannot do is refused
//!   with a reason instead of rewriting the file and losing what is in it;
//! * ENV is `KEY=value` lines; comments stay, a missing key is appended, and a
//!   nested path is refused because the format has no nesting.
//!
//! Reading is best-effort: a missing key or a value this build cannot represent
//! answers `None`, which the preview shows as "not set" rather than inventing it.
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Json,
    Toml,
    Yaml,
    Env,
}

impl Format {
    pub fn of(extension: &str, declared: Option<&str>) -> Self {
        // The file's own name wins; `format` is the fallback magpie documents.
        match extension {
            "json" | "jsonc" => Format::Json,
            "yaml" | "yml" => Format::Yaml,
            "toml" => Format::Toml,
            "env" => Format::Env,
            _ => match declared.unwrap_or("json").to_ascii_lowercase().as_str() {
                "yaml" | "yml" => Format::Yaml,
                "toml" => Format::Toml,
                "env" => Format::Env,
                _ => Format::Json,
            },
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::Json => "json",
            Format::Toml => "toml",
            Format::Yaml => "yaml",
            Format::Env => "env",
        }
    }

    /// The text a file starts as when it does not exist yet.
    pub fn empty_text(self) -> &'static str {
        match self {
            Format::Json => "{}\n",
            _ => "",
        }
    }

    /// Whether this text can be edited at all. A TOML file that does not parse
    /// is left exactly as it is — the reference's rule, and the only safe one.
    pub fn parses(self, text: &str) -> Result<(), &'static str> {
        match self {
            Format::Json => crate::jsondoc::JsonDocument::parse(text)
                .map(|_| ())
                .map_err(|_| "unparsable_json"),
            Format::Toml => {
                if text.trim().is_empty() {
                    return Ok(());
                }
                text.parse::<toml_edit::DocumentMut>()
                    .map(|_| ())
                    .map_err(|_| "unparsable_toml")
            }
            // YAML is edited by line; there is no parser to disagree with. The
            // writer only touches lines whose indentation it understands.
            Format::Yaml | Format::Env => Ok(()),
        }
    }
}

pub fn read_value(format: Format, text: &str, path: &[&str]) -> Option<Value> {
    match format {
        Format::Json => {
            let document = crate::jsondoc::JsonDocument::parse(text).ok()?;
            let raw = document.get(text, path)?;
            serde_json::from_str(&raw).ok()
        }
        Format::Toml => toml_read(text, path),
        Format::Yaml => yaml_read(text, path),
        Format::Env => env_read(text, path),
    }
}

pub fn write_value(
    format: Format,
    text: &str,
    path: &[&str],
    value: &Value,
) -> Result<String, String> {
    match format {
        Format::Json => crate::jsondoc::set_path(text, path, value).map_err(|why| why.to_owned()),
        Format::Toml => toml_write(text, path, value),
        Format::Yaml => yaml_write(text, path, value),
        Format::Env => env_write(text, path, value),
    }
}

// ---------------------------------------------------------------- TOML

fn toml_read(text: &str, path: &[&str]) -> Option<Value> {
    let document: toml_edit::DocumentMut = text.parse().ok()?;
    let (last, parents) = path.split_last()?;
    let mut table = document.as_table();
    for part in parents {
        table = table.get(part)?.as_table()?;
    }
    toml_value(table.get(last)?)
}

fn toml_value(item: &toml_edit::Item) -> Option<Value> {
    let value = item.as_value()?;
    match value {
        toml_edit::Value::String(text) => Some(Value::String(text.value().clone())),
        toml_edit::Value::Integer(number) => Some(json!(*number.value())),
        toml_edit::Value::Float(number) => Some(json!(*number.value())),
        toml_edit::Value::Boolean(flag) => Some(json!(*flag.value())),
        toml_edit::Value::Datetime(stamp) => Some(Value::String(stamp.value().to_string())),
        toml_edit::Value::Array(array) => array
            .iter()
            .map(toml_scalar_from_value)
            .collect::<Option<Vec<_>>>()
            .map(Value::Array),
        toml_edit::Value::InlineTable(table) => {
            let mut object = serde_json::Map::new();
            for (key, value) in table.iter() {
                object.insert(key.to_owned(), toml_scalar_from_value(value)?);
            }
            Some(Value::Object(object))
        }
    }
}

fn toml_scalar_from_value(value: &toml_edit::Value) -> Option<Value> {
    match value {
        toml_edit::Value::String(text) => Some(Value::String(text.value().clone())),
        toml_edit::Value::Integer(number) => Some(json!(*number.value())),
        toml_edit::Value::Float(number) => Some(json!(*number.value())),
        toml_edit::Value::Boolean(flag) => Some(json!(*flag.value())),
        _ => None,
    }
}

fn toml_write(text: &str, path: &[&str], value: &Value) -> Result<String, String> {
    let mut document: toml_edit::DocumentMut = if text.trim().is_empty() {
        toml_edit::DocumentMut::new()
    } else {
        text.parse().map_err(|_| "toml_does_not_parse".to_owned())?
    };
    match value {
        // An object is written as a table of its own, as the reference says.
        Value::Object(members) => {
            for (key, member) in members {
                let mut child: Vec<&str> = path.to_vec();
                let owned = key.clone();
                child.push(owned.as_str());
                let updated = toml_write(&document.to_string(), &child, member)?;
                document = updated
                    .parse()
                    .map_err(|_| "toml_does_not_parse".to_owned())?;
            }
            Ok(document.to_string())
        }
        _ => {
            let (last, parents) = path.split_last().ok_or("empty_path")?;
            let mut table = document.as_table_mut();
            for part in parents {
                table = table
                    .entry(part)
                    .or_insert(toml_edit::Item::Table(toml_edit::Table::new()))
                    .as_table_mut()
                    .ok_or_else(|| format!("toml_path_is_not_a_table:{part}"))?;
            }
            if table
                .get(last)
                .is_some_and(|existing| existing.is_table() || existing.is_array_of_tables())
            {
                return Err(format!("toml_existing_is_a_table:{last}"));
            }
            let item = toml_item(value)?;
            table.insert(last, item);
            Ok(document.to_string())
        }
    }
}

fn toml_item(value: &Value) -> Result<toml_edit::Item, String> {
    let value = match value {
        Value::String(text) => toml_edit::value(text.clone()),
        Value::Bool(flag) => toml_edit::value(*flag),
        Value::Number(number) => {
            if let Some(value) = number.as_i64() {
                toml_edit::value(value)
            } else if let Some(value) = number.as_f64() {
                toml_edit::value(value)
            } else {
                return Err("toml_number_unsupported".to_owned());
            }
        }
        Value::Array(items) => {
            let mut array = toml_edit::Array::new();
            for item in items {
                match item {
                    Value::String(text) => array.push(text.clone()),
                    Value::Bool(flag) => array.push(*flag),
                    Value::Number(number) => {
                        if let Some(value) = number.as_i64() {
                            array.push(value);
                        } else if let Some(value) = number.as_f64() {
                            array.push(value);
                        } else {
                            return Err("toml_number_unsupported".to_owned());
                        }
                    }
                    _ => return Err("toml_array_member_unsupported".to_owned()),
                }
            }
            toml_edit::value(array)
        }
        Value::Null => return Err("toml_null_unsupported".to_owned()),
        Value::Object(_) => return Err("toml_object_needs_a_table_path".to_owned()),
    };
    Ok(value)
}

// ---------------------------------------------------------------- YAML
//
// A deliberately small line editor. It replaces a value it can see, appends a
// flat key, and builds a new file from the patch; it never reformats or
// re-serialises the file, so comments and any structure it does not touch stay.

fn yaml_read(text: &str, path: &[&str]) -> Option<Value> {
    let lines: Vec<&str> = text.lines().collect();
    let (index, _) = yaml_locate(&lines, path)?;
    let line = lines[index];
    let rest = line.trim_start().split_once(':')?.1;
    let value = yaml_strip_comment(rest).trim();
    if value.is_empty() {
        return None;
    }
    Some(yaml_scalar(value))
}

/// The line holding `path`'s last part, and its nesting depth.
fn yaml_locate(lines: &[&str], path: &[&str]) -> Option<(usize, usize)> {
    let mut depth = 0usize;
    let mut start = 0usize;
    for (position, part) in path.iter().enumerate() {
        let last = position + 1 == path.len();
        let mut found = None;
        for (index, line) in lines.iter().enumerate().skip(start) {
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            let indent = line.len() - line.trim_start().len();
            if indent / 2 != depth {
                continue;
            }
            let Some((key, _)) = line.trim_start().split_once(':') else {
                continue;
            };
            if key.trim() != *part {
                continue;
            }
            found = Some(index);
            break;
        }
        let index = found?;
        if last {
            return Some((index, depth));
        }
        start = index + 1;
        depth += 1;
    }
    None
}

fn yaml_strip_comment(rest: &str) -> &str {
    let mut quoted: Option<char> = None;
    let mut previous = ' ';
    for (index, ch) in rest.char_indices() {
        if let Some(quote) = quoted {
            if ch == quote && previous != '\\' {
                quoted = None;
            }
        } else if ch == '"' || ch == '\'' {
            quoted = Some(ch);
        } else if ch == '#' && previous.is_whitespace() {
            return &rest[..index];
        }
        previous = ch;
    }
    rest
}

fn yaml_scalar(raw: &str) -> Value {
    serde_json::from_str(raw)
        .ok()
        .or_else(|| {
            // YAML scalars that are not JSON strings: keep them as text.
            Some(Value::String(raw.trim_matches(['"', '\'']).to_owned()))
        })
        .unwrap_or(Value::Null)
}

fn yaml_render(value: &Value, depth: usize) -> Result<Vec<String>, String> {
    let pad = "  ".repeat(depth);
    match value {
        Value::String(text) => Ok(vec![format!(
            "{pad}{}",
            serde_json::to_string(text).map_err(|_| "yaml_string_unsupported".to_owned())?
        )]),
        Value::Bool(_) | Value::Number(_) => Ok(vec![format!("{pad}{value}")]),
        Value::Array(_) => Ok(vec![format!(
            "{pad}{}",
            serde_json::to_string(value).map_err(|_| "yaml_value_unsupported".to_owned())?
        )]),
        Value::Object(members) => {
            let mut lines = Vec::new();
            for (key, member) in members {
                match member {
                    Value::Object(_) => {
                        lines.push(format!("{pad}{key}:"));
                        lines.extend(yaml_render(member, depth + 1)?);
                    }
                    _ => {
                        let rendered = yaml_render(member, 0)?;
                        let line = rendered.first().cloned().unwrap_or_default();
                        lines.push(format!("{pad}{key}: {line}"));
                    }
                }
            }
            Ok(lines)
        }
        Value::Null => Err("yaml_null_unsupported".to_owned()),
    }
}

fn yaml_write(text: &str, path: &[&str], value: &Value) -> Result<String, String> {
    if path.is_empty() {
        return Err("empty_path".to_owned());
    }
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    match yaml_locate(&lines.iter().map(String::as_str).collect::<Vec<_>>(), path) {
        Some((index, depth)) => {
            let rendered = yaml_render(value, 0)?;
            let scalar = rendered.first().cloned().unwrap_or_default();
            if value.is_object() {
                return yaml_write_block(&lines, index, depth, value);
            }
            let line = lines[index].clone();
            let (prefix, rest) = line.split_once(':').ok_or("yaml_line_invalid")?;
            let comment = {
                let kept = yaml_strip_comment(rest);
                // Keep the spaces before the comment: `key: v  # note` must not
                // come back as `key: v# note`.
                rest[kept.trim_end().len()..].to_owned()
            };
            let mut replaced = format!("{prefix}: {scalar}{comment}");
            // Keep a trailing newline out of the line itself.
            if replaced.ends_with('\n') {
                replaced.pop();
            }
            lines[index] = replaced;
            Ok(join_lines(&lines, text))
        }
        None => {
            // A flat key may be appended; a nested one needs its parents, and
            // inventing them in a file with its own layout is not safe.
            if path.len() == 1 {
                let mut new_lines = yaml_render(value, 0)?;
                let scalar = new_lines.pop().unwrap_or_default();
                lines.push(format!("{}: {scalar}", path[0]));
                Ok(join_lines(&lines, text))
            } else {
                if text.trim().is_empty() {
                    let mut object = serde_json::Map::new();
                    let mut cursor = &mut object;
                    for part in &path[..path.len() - 1] {
                        let next = cursor
                            .entry((*part).to_owned())
                            .or_insert_with(|| Value::Object(serde_json::Map::new()));
                        cursor = next.as_object_mut().ok_or("yaml_parent_is_not_a_map")?;
                    }
                    cursor.insert(path[path.len() - 1].to_owned(), value.clone());
                    return Ok(yaml_render(&Value::Object(object), 0)?.join("\n") + "\n");
                }
                Err("yaml_parent_missing".to_owned())
            }
        }
    }
}

/// Replace a mapping's members, keeping the rest of the document as it was.
fn yaml_write_block(
    lines: &[String],
    index: usize,
    depth: usize,
    value: &Value,
) -> Result<String, String> {
    let Some(members) = value.as_object() else {
        return Err("yaml_object_expected".to_owned());
    };
    let pad = "  ".repeat(depth + 1);
    let mut out: Vec<String> = Vec::new();
    for (position, line) in lines.iter().enumerate() {
        out.push(line.clone());
        if position != index {
            continue;
        }
        for (key, member) in members {
            match member {
                Value::Object(_) => {
                    return Err("yaml_nested_object_unsupported".to_owned());
                }
                _ => {
                    let rendered = yaml_render(member, 0)?;
                    let scalar = rendered.first().cloned().unwrap_or_default();
                    let existing = out
                        .iter()
                        .skip(index + 1)
                        .take_while(|line| {
                            let indent = line.len() - line.trim_start().len();
                            line.trim().is_empty() || indent > depth * 2
                        })
                        .position(|line| {
                            line.trim_start()
                                .split_once(':')
                                .is_some_and(|(name, _)| name.trim() == key.as_str())
                        });
                    match existing {
                        Some(offset) => {
                            let line_index = index + 1 + offset;
                            let line = out[line_index].clone();
                            let (prefix, rest) = line.split_once(':').ok_or("yaml_line_invalid")?;
                            let kept = yaml_strip_comment(rest);
                            let comment = rest[kept.trim_end().len()..].to_owned();
                            out[line_index] = format!("{prefix}: {scalar}{comment}");
                        }
                        None => out.push(format!("{pad}{key}: {scalar}")),
                    }
                }
            }
        }
    }
    Ok(out.join("\n") + if lines.last().is_some() { "\n" } else { "" })
}

fn join_lines(lines: &[String], original: &str) -> String {
    let mut out = lines.join("\n");
    if original.ends_with('\n') || !original.is_empty() {
        out.push('\n');
    }
    out
}

// ---------------------------------------------------------------- ENV

fn env_key<'a>(path: &[&'a str]) -> Result<&'a str, String> {
    match path {
        [key] => Ok(key),
        _ => Err("env_has_no_nesting".to_owned()),
    }
}

fn env_read(text: &str, path: &[&str]) -> Option<Value> {
    let key = env_key(path).ok()?;
    for line in text.lines() {
        let trimmed = line.trim_start();
        let trimmed = trimmed.strip_prefix("export ").unwrap_or(trimmed);
        let Some((name, rest)) = trimmed.split_once('=') else {
            continue;
        };
        if name.trim() != key {
            continue;
        }
        let raw = rest.split(" #").next().unwrap_or(rest).trim();
        return Some(Value::String(raw.trim_matches(['"', '\'']).to_owned()));
    }
    None
}

fn env_write(text: &str, path: &[&str], value: &Value) -> Result<String, String> {
    let key = env_key(path)?;
    let rendered = match value {
        Value::String(text) => {
            if text.contains(['\n', '\r']) {
                return Err("env_value_has_a_newline".to_owned());
            }
            text.clone()
        }
        Value::Bool(_) | Value::Number(_) => value.to_string(),
        Value::Null | Value::Array(_) | Value::Object(_) => {
            return Err("env_value_unsupported".to_owned())
        }
    };
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    for line in &mut lines {
        let trimmed = line.trim_start();
        let (export, rest) = match trimmed.strip_prefix("export ") {
            Some(rest) => ("export ", rest),
            None => ("", trimmed),
        };
        let Some((name, value_part)) = rest.split_once('=') else {
            continue;
        };
        if name.trim() != key {
            continue;
        }
        let comment = value_part
            .find(" #")
            .map(|at| value_part[at..].to_owned())
            .unwrap_or_default();
        let indent = &line[..line.len() - trimmed.len()];
        *line = format!("{indent}{export}{key}={rendered}{comment}");
        return Ok(join_lines(&lines, text));
    }
    lines.push(format!("{key}={rendered}"));
    Ok(join_lines(&lines, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_keeps_comments_and_writes_nested_tables() {
        let text = "# keep me\nmodel = \"old\" # and me\n\n[model_providers.magpie]\nbase_url = \"http://old\"\n";
        let read = read_value(
            Format::Toml,
            text,
            &["model_providers", "magpie", "base_url"],
        );
        assert_eq!(read, Some(Value::String("http://old".into())));
        let edited = write_value(
            Format::Toml,
            text,
            &["model_providers", "magpie", "base_url"],
            &json!("http://new"),
        )
        .unwrap();
        assert!(edited.contains("# keep me"));
        assert!(edited.contains("base_url = \"http://new\""));
        // The object form becomes tables of its own.
        let with_object = write_value(
            Format::Toml,
            &edited,
            &["model_providers", "magpie", "headers"],
            &json!({"x-title": "a", "x-tag": "b"}),
        )
        .unwrap();
        assert!(
            with_object.contains("[model_providers.magpie.headers]"),
            "{with_object}"
        );
        assert!(with_object.contains("x-title = \"a\""), "{with_object}");
        // A scalar may not silently replace a table that is there.
        assert_eq!(
            write_value(
                Format::Toml,
                &with_object,
                &["model_providers"],
                &json!("x")
            )
            .unwrap_err(),
            "toml_existing_is_a_table:model_providers"
        );
    }

    #[test]
    fn a_toml_file_that_does_not_parse_is_refused_not_rewritten() {
        assert_eq!(
            Format::Toml.parses("this is not toml = [").unwrap_err(),
            "unparsable_toml"
        );
        assert!(Format::Toml.parses("").is_ok());
    }

    #[test]
    fn yaml_replaces_a_value_and_keeps_its_comment() {
        let text = "# header\nmodel: old  # keep\nnested:\n  key: before\n";
        let edited = write_value(Format::Yaml, text, &["model"], &json!("gpt-4o")).unwrap();
        assert!(edited.contains("model: \"gpt-4o\"  # keep"), "{edited}");
        assert!(edited.starts_with("# header"));
        let nested = write_value(Format::Yaml, &edited, &["nested", "key"], &json!(true)).unwrap();
        assert!(nested.contains("  key: true"), "{nested}");
    }

    #[test]
    fn yaml_appends_a_flat_key_and_builds_a_nested_file() {
        let text = "# only a comment\n";
        let edited =
            write_value(Format::Yaml, text, &["show-model-warnings"], &json!(false)).unwrap();
        assert!(edited.contains("show-model-warnings: false"), "{edited}");
        let built = write_value(Format::Yaml, "", &["llm", "model"], &json!("m")).unwrap();
        assert_eq!(built, "llm:\n  model: \"m\"\n");
        // A nested path in an existing file needs its parents; it is refused
        // rather than appended at the wrong depth.
        assert_eq!(
            write_value(Format::Yaml, "model: m\n", &["llm", "model"], &json!("x")).unwrap_err(),
            "yaml_parent_missing"
        );
    }

    #[test]
    fn env_replaces_and_appends_keeping_comments() {
        let text = "# creds\nexport OPENAI_API_KEY=old # keep\n";
        let edited = env_write(text, &["OPENAI_API_KEY"], &json!("new")).unwrap();
        assert!(
            edited.contains("export OPENAI_API_KEY=new # keep"),
            "{edited}"
        );
        let appended = env_write(&edited, &["OTHER"], &json!("x")).unwrap();
        assert!(appended.contains("OTHER=x"));
        assert_eq!(
            env_write(text, &["a", "b"], &json!("x")).unwrap_err(),
            "env_has_no_nesting"
        );
    }
}
