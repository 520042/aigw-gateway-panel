//! Which file of a package is its module.
//!
//! A Magpie/OpenCode plugin names its entry point the way any npm package does:
//! `exports["."]`, else `main`, else a bare `index.*`. Only the last of those was
//! ever honoured here, so a package laid out as `src/index.js` or
//! `magpie/index.mjs` — both of which exist on npm today — was reported as
//! "package/index.mjs missing" and could not be loaded at all.
//!
//! The rules follow what Node itself resolves for an ES module, restricted to the
//! shapes a plugin uses:
//!
//!   * `exports` as a string → that path;
//!   * `exports["."]` as a string → that path;
//!   * `exports["."]` as an object → `import`, then `default`, then `node`;
//!   * else `main`;
//!   * else `index.mjs`, `index.js`, `index.cjs` in that order.
//!
//! Every candidate is a path *inside* the package directory and is checked to be
//! a regular file before it is returned, so a manifest cannot point the loader at
//! a path outside the extracted package.

use anyhow::{anyhow, ensure, Result};
use std::io::Read;
use std::path::{Path, PathBuf};

/// The entry a `package.json` names, relative to the package root, or `None`
/// when the manifest says nothing usable.
///
/// `manifest` is the parsed `package.json`. A malformed value (an `exports` that
/// is neither a string nor an object, a `main` that is not a string) yields
/// `None` rather than an error: a package with a broken `exports` still has a
/// `main` worth trying, and Node would fall through the same way.
/// Every module a package declares, most specific first.
///
/// A package may publish several entry points for different hosts. OrcaTerm's
/// `exports["."]` is its **OpenCode 2.x** helper module — a bag of utilities
/// with no plugin factory — while its magpie plugin is `main` (`opencode.mjs`,
/// which re-exports the real factory from `index.mjs`). Resolving only the first
/// name found loaded the helper and reported "no provider", so every candidate
/// is returned and the caller tries them in order.
///
/// Order: `exports["."]`, `main`, `magpie.<hook>`, then the bare `index.*` names.
pub fn declared_entries(manifest: &serde_json::Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |path: String| {
        let trimmed = path.trim().trim_start_matches("./").to_owned();
        if !trimmed.is_empty() && !out.contains(&trimmed) {
            out.push(trimmed);
        }
    };
    if let Some(exports) = manifest.get("exports") {
        if let Some(path) = from_exports(exports) {
            push(path);
        }
    }
    if let Some(main) = manifest.get("main").and_then(serde_json::Value::as_str) {
        push(main.to_owned());
    }
    // A hook-only plugin names its file in `magpie.<hook>` and often has neither
    // `main` nor `exports` (`magpie-turn-guard`: `magpie.middleware =
    // "./src/index.js"`). Without this, such a package has no entry at all.
    if let Some(hook) = magpie_hook_entry(manifest) {
        push(hook);
    }
    out
}

/// The module a `magpie.<hook>` declaration names, if any.
///
/// `magpie.agent` / `middleware` / `tools` / `search` / `routing` / `page` may be
/// a path string; `page` is usually an object with its own `file` (an HTML page,
/// not a module), so only a string is taken as a module path.
pub fn magpie_hook_entry(manifest: &serde_json::Value) -> Option<String> {
    let magpie = manifest.get("magpie")?;
    // `gateway` is the routing/usage module (`*.gateway.js`); a package that
    // only ships one has no OpenCode `main`, and must still resolve.
    for hook in [
        "agent",
        "gateway",
        "middleware",
        "tools",
        "search",
        "routing",
    ] {
        if let Some(path) = magpie.get(hook).and_then(serde_json::Value::as_str) {
            let trimmed = path.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

fn from_exports(exports: &serde_json::Value) -> Option<String> {
    match exports {
        serde_json::Value::String(path) => non_empty(path),
        serde_json::Value::Object(map) => {
            // A conditional map at the top level (`{"import": …, "default": …}`)
            // is the other common shape beside `{".": …}`.
            if let Some(dot) = map.get(".") {
                return from_exports(dot);
            }
            for key in ["import", "default", "node"] {
                if let Some(value) = map.get(key) {
                    if let Some(path) = from_exports(value) {
                        return Some(path);
                    }
                }
            }
            None
        }
        _ => None,
    }
}

fn non_empty(path: &str) -> Option<String> {
    let trimmed = path.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Every existing entry file inside an extracted package, in declared order.
///
/// A package may name several (`exports` for one host, `main` for another), and
/// which one actually exports a plugin is not knowable from the manifest — only
/// from running it. The caller tries each in turn.
pub fn resolve_all(dir: &Path, manifest: Option<&serde_json::Value>) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut candidates: Vec<String> = manifest.map(declared_entries).unwrap_or_default();
    candidates.extend(["index.mjs", "index.js", "index.cjs"].map(str::to_owned));
    for declared in candidates {
        let Ok(candidate) = join_inside(dir, &declared) else {
            continue;
        };
        if candidate.is_file() && !found.contains(&candidate) {
            found.push(candidate);
        }
    }
    found
}

/// Resolve the entry file inside an extracted package directory.
///
/// Returns the first existing candidate. `manifest` is `package.json`'s parsed
/// content when it could be read; `None` means the caller could not read one, and
/// only the `index.*` fallbacks are tried.
///
/// Errors name what was looked for, so a failing package reports "no entry among
/// …" instead of a bare "missing".
pub fn resolve(dir: &Path, manifest: Option<&serde_json::Value>) -> Result<PathBuf> {
    let mut tried: Vec<String> = manifest.map(declared_entries).unwrap_or_default();
    tried.extend(["index.mjs", "index.js", "index.cjs"].map(str::to_owned));
    if let Some(found) = resolve_all(dir, manifest).into_iter().next() {
        return Ok(found);
    }
    Err(anyhow!(
        "package declares no module (looked for {})",
        tried.join(", ")
    ))
}

/// Every existing module a package declares inside a tarball, in declared order.
pub fn resolve_all_in_tarball(
    reader: &mut tar::Archive<impl std::io::Read>,
) -> Result<Vec<String>> {
    let (manifest, files) = scan_tarball(reader)?;
    let mut candidates: Vec<String> = manifest.as_ref().map(declared_entries).unwrap_or_default();
    candidates.extend(["index.mjs", "index.js", "index.cjs"].map(str::to_owned));
    let mut out: Vec<String> = Vec::new();
    for declared in candidates {
        if files.iter().any(|file| file == &declared) && !out.contains(&declared) {
            out.push(declared);
        }
    }
    if out.is_empty() {
        let tried = manifest.as_ref().map(declared_entries).unwrap_or_default();
        return Err(anyhow!(
            "package declares no module (looked for {}, index.mjs/js/cjs)",
            tried.join(", ")
        ));
    }
    Ok(out)
}

/// Read a tarball's `package.json` and file list, without extracting anything.
fn scan_tarball(
    reader: &mut tar::Archive<impl std::io::Read>,
) -> Result<(Option<serde_json::Value>, Vec<String>)> {
    let mut manifest: Option<serde_json::Value> = None;
    let mut files: Vec<String> = Vec::new();
    for entry in reader.entries()? {
        let mut entry = entry?;
        // A codeload tarball's first entry is `pax_global_header`: commit
        // metadata with no path. Skipping it keeps the entry list to files.
        if entry.header().entry_type() == tar::EntryType::XGlobalHeader {
            continue;
        }
        let path = entry.path()?;
        let text = path.to_string_lossy().into_owned();
        ensure!(
            !text.contains('\\') && !text.split('/').any(|part| part == ".."),
            "unsafe tar path"
        );
        // npm roots the archive at `package/`; codeload at
        // `<owner>-<repo>-<sha>/`. Both are the package root.
        let rel = match text.strip_prefix("package/") {
            Some(rel) => rel.to_owned(),
            None => match text.split_once('/') {
                Some((_root, rel)) if !rel.is_empty() => rel.to_owned(),
                _ => continue,
            },
        };
        if rel.is_empty() || rel.ends_with('/') {
            continue;
        }
        files.push(rel.clone());
        if rel == "package.json" {
            let mut buf = Vec::new();
            entry
                .by_ref()
                .take(256 * 1024)
                .read_to_end(&mut buf)
                .map_err(|_| anyhow!("read manifest"))?;
            manifest = serde_json::from_slice(&buf).ok();
        }
    }
    Ok((manifest, files))
}

/// The first existing module a package declares inside a tarball, as a
/// `package/…` path. For callers that can only evaluate one module.
pub fn resolve_in_tarball(reader: &mut tar::Archive<impl std::io::Read>) -> Result<String> {
    resolve_all_in_tarball(reader).map(|all| format!("package/{}", all[0]))
}

/// Join a manifest-declared path onto the package directory, refusing anything
/// that escapes it. A leading `./` is the normal spelling; `..`, a drive letter
/// or an absolute path is not.
fn join_inside(dir: &Path, declared: &str) -> Result<PathBuf> {
    let relative = declared.trim_start_matches("./");
    ensure!(
        !relative.is_empty() && !relative.contains('\\') && !relative.contains('\0'),
        "entry path is not a plain relative path: {declared}"
    );
    let mut path = dir.to_path_buf();
    for part in relative.split('/') {
        ensure!(
            !part.is_empty() && part != "." && part != "..",
            "entry path escapes the package: {declared}"
        );
        path.push(part);
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exports_string_comes_before_main_and_both_are_kept() {
        // Both are candidates: a package can publish one entry point per host,
        // and only running them says which one exports a plugin.
        let manifest = json!({ "exports": "./lib/entry.mjs", "main": "./other.js" });
        let entries = declared_entries(&manifest);
        assert_eq!(entries.first().map(String::as_str), Some("lib/entry.mjs"));
        assert!(entries.contains(&"other.js".to_owned()), "{entries:?}");
    }

    #[test]
    fn exports_dot_object_prefers_import_then_default() {
        let with_import =
            json!({ "exports": { ".": { "types": "./x.d.ts", "import": "./a.mjs" } } });
        assert_eq!(
            declared_entries(&with_import).first().map(String::as_str),
            Some("a.mjs")
        );
        let with_default =
            json!({ "exports": { ".": { "require": "./a.cjs", "default": "./b.mjs" } } });
        assert_eq!(
            declared_entries(&with_default).first().map(String::as_str),
            Some("b.mjs")
        );
        let with_node = json!({ "exports": { ".": { "node": "./n.mjs" } } });
        assert_eq!(
            declared_entries(&with_node).first().map(String::as_str),
            Some("n.mjs")
        );
    }

    #[test]
    fn exports_object_at_top_level_is_read_too() {
        let manifest = json!({ "exports": { "import": "./top.mjs", "default": "./fallback.mjs" } });
        assert_eq!(
            declared_entries(&manifest).first().map(String::as_str),
            Some("top.mjs")
        );
    }

    #[test]
    fn main_is_used_when_exports_says_nothing_usable() {
        let manifest = json!({ "exports": { "./server": "./server.mjs" }, "main": "./index.mjs" });
        assert_eq!(
            declared_entries(&manifest).first().map(String::as_str),
            Some("index.mjs")
        );
    }

    #[test]
    fn no_declaration_yields_no_candidates() {
        assert!(declared_entries(&json!({})).is_empty());
        assert!(declared_entries(&json!({ "main": "   " })).is_empty());
        assert!(declared_entries(&json!({ "exports": 7 })).is_empty());
    }

    #[test]
    fn a_helper_exports_module_does_not_hide_the_main_plugin() {
        // OrcaTerm publishes `exports["."]` as its OpenCode 2.x utility module
        // (no plugin factory) and its magpie plugin as `main`. Resolving only
        // `exports` loaded the helper and reported "no provider".
        let manifest = json!({
            "exports": { ".": "./opencode2.mjs" },
            "main": "./opencode.mjs"
        });
        let entries = declared_entries(&manifest);
        assert_eq!(
            entries,
            vec!["opencode2.mjs".to_owned(), "opencode.mjs".to_owned()]
        );
    }

    #[test]
    fn a_hook_declared_file_is_also_a_candidate() {
        // `magpie-turn-guard` has neither `main` nor `exports`.
        let manifest = json!({ "magpie": { "middleware": "./src/index.js" } });
        assert_eq!(declared_entries(&manifest), vec!["src/index.js".to_owned()]);
    }

    #[test]
    fn a_path_leaving_the_package_is_refused() {
        let dir = std::path::Path::new("/tmp/pkg");
        assert!(join_inside(dir, "../escape.mjs").is_err());
        assert!(join_inside(dir, "/abs.mjs").is_err());
        assert!(join_inside(dir, "a\\b.mjs").is_err());
        assert!(join_inside(dir, "").is_err());
        assert!(join_inside(dir, "./ok.mjs").is_ok());
    }

    #[test]
    fn resolve_falls_back_to_index_when_manifest_names_nothing() {
        let dir = std::env::temp_dir().join(format!("gw-entry-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("index.js"), "export const x = 1;\n").unwrap();
        let resolved = resolve(&dir, Some(&json!({}))).unwrap();
        assert!(resolved.ends_with("index.js"), "{resolved:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_reports_every_candidate_it_tried() {
        let dir = std::env::temp_dir().join(format!("gw-entry-none-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let error = resolve(&dir, Some(&json!({ "main": "./missing.mjs" }))).unwrap_err();
        let text = error.to_string();
        assert!(text.contains("missing.mjs"), "{text}");
        assert!(text.contains("index.mjs"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
