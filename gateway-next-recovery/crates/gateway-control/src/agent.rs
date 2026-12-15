//! Configuring a local application from one of its own **agent packages**.
//!
//! Magpie's agent contract is declarative: a package exports `agent` (which file
//! it edits, which key holds the model) and `connect({ gateway, model, models })`
//! which returns the keys to write. Nothing in the package writes anything; the
//! host runs the module with no filesystem writes and no network.
//!
//! This module turns that into a two-step flow the operator drives:
//!
//! 1. `preview` runs `connect`, resolves the target file, and reports every key
//!    that would change, with its current value. It writes nothing.
//! 2. `apply` requires `confirm: true` **and** the hash of the previewed key set,
//!    so a stale preview cannot be applied. It backs up each file it touches,
//!    then edits the confirmed keys in place — the user's other keys, order and
//!    comments stay (see [`crate::jsondoc`]).
//!
//! `restore` puts the backup back and deletes the access key that `apply`
//! created, so switching the agent off is as reversible as magpie's own Agents
//! page.
//!
//! What this build does not do, and says so in the preview: YAML/TOML/env files,
//! the Library (instructions, MCP servers, skills), `launch`/`base` wrappers and
//! an agent's own model picker (`own`). A key path that cannot be written is
//! never half-applied.
use crate::{ApiError, GatewayContext};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    Json,
};
use gateway_storage::packages::InstalledPackage;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::path::{Component, PathBuf};

const MAX_CONFIG_BYTES: u64 = 1024 * 1024;
const MAX_MODELS_FOR_CONNECT: usize = 200;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewInput {
    /// Where the agent should reach this gateway. Defaults to the address the
    /// console was opened on.
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplyInput {
    pub confirm: bool,
    pub paths_hash: String,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestoreInput {
    pub confirm: bool,
}

/// One key that would change.
#[derive(Debug, Clone)]
struct Change {
    key: String,
    current: Option<Value>,
    next: Value,
}

/// One file the agent points at.
#[derive(Debug)]
struct Target {
    display: String,
    path: PathBuf,
    format: String,
    supported: bool,
    reason: Option<String>,
    exists: bool,
    changes: Vec<Change>,
}

/// Everything a preview decides, shared by preview and apply so the two cannot
/// disagree about which keys are written.
struct Preview {
    agent_id: String,
    agent_name: String,
    notice: Option<String>,
    targets: Vec<Target>,
    not_applied: Vec<String>,
    warnings: Vec<String>,
    paths_hash: String,
    gateway: Value,
    models: Vec<Value>,
    /// Present when the agent declares a model key.
    model_key: Option<String>,
}

pub async fn preview(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<PreviewInput>,
) -> Result<Json<Value>, ApiError> {
    let base = base_url(&headers, input.base_url.as_deref());
    let preview = build_preview(&state, &id, &base, input.model.as_deref()).await?;
    Ok(Json(describe(&preview, None)))
}

pub async fn apply(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<ApplyInput>,
) -> Result<Json<Value>, ApiError> {
    if !input.confirm {
        return Err(ApiError::new(400, "AGENT_CONFIRM_REQUIRED").detail(
            "apply writes files; the request must carry confirm: true after the operator saw the preview",
        ));
    }
    let base = base_url(&headers, input.base_url.as_deref());
    // The first pass is the confirmed one: it is what the operator saw. Its key
    // set must match the hash they approved, or the files may have changed under
    // them (a config edited by hand, a new model list).
    let preview = build_preview(&state, &id, &base, input.model.as_deref()).await?;
    if preview.paths_hash != input.paths_hash {
        return Err(ApiError::new(409, "AGENT_PREVIEW_STALE").detail(
            "the set of keys to write changed since the preview; preview again and confirm the new set",
        ));
    }
    // One unsupported target is enough to refuse: writing the others would leave
    // the agent half-configured, which is worse than not touching it.
    if let Some(target) = preview
        .targets
        .iter()
        .find(|t| !t.supported && !t.changes.is_empty())
    {
        return Err(
            ApiError::new(409, "AGENT_FILE_UNSUPPORTED").detail(&format!(
                "{}: {}",
                target.display,
                target.reason.clone().unwrap_or_default()
            )),
        );
    }

    let package = installed_package(&state, &id)?;
    let dir = state
        .data_dir
        .as_deref()
        .map(|root| crate::materialize::package_dir(root, &package.id));
    let key = ensure_agent_key(&state, &package, &preview)?;
    let real =
        build_preview_with_key(&state, &id, &base, input.model.as_deref(), &key.token).await?;
    // The values may differ (the key is real now); the keys must not.
    if key_paths(&real) != key_paths(&preview) {
        return Err(ApiError::new(409, "AGENT_PATCH_CHANGED")
            .detail("the agent's connect produced a different set of keys for the final write"));
    }
    let data_dir = state
        .data_dir
        .clone()
        .ok_or_else(|| ApiError::new(500, "DATA_DIR_UNAVAILABLE"))?;
    let backup_dir = data_dir.join("backups").join(format!(
        "agent-{}-{}-{}",
        package.id,
        preview.agent_id,
        gateway_domain::now_ms()
    ));
    std::fs::create_dir_all(&backup_dir).map_err(|_| ApiError::new(500, "AGENT_BACKUP_FAILED"))?;

    let mut manifest = Vec::new();
    let mut applied = Vec::new();
    for target in &real.targets {
        if target.changes.is_empty() {
            continue;
        }
        let original = std::fs::read(&target.path)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok());
        let existed = original.is_some();
        let format = crate::configdoc::Format::of(&target.format, None);
        let text = original
            .clone()
            .unwrap_or_else(|| format.empty_text().to_owned());
        let mut edited = text.clone();
        for change in &target.changes {
            let path: Vec<&str> = change.key.split('.').collect();
            edited = crate::configdoc::write_value(format, &edited, &path, &change.next).map_err(
                |why| {
                    ApiError::new(422, "AGENT_EDIT_REFUSED")
                        .detail(&format!("{} ({why})", target.display))
                },
            )?;
        }
        // The editor works in LF. A CRLF file is converted back on the way out so
        // the operator's file keeps its line endings.
        let crlf = text.contains("\r\n");
        let out = if crlf {
            edited.replace("\r\n", "\n").replace('\n', "\r\n")
        } else {
            edited
        };
        if existed {
            let name = target
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "config".into());
            let backup = backup_dir.join(format!("{}-{name}", manifest.len()));
            std::fs::copy(&target.path, &backup)
                .map_err(|_| ApiError::new(500, "AGENT_BACKUP_FAILED"))?;
        }
        write_atomically(&target.path, &out)?;
        manifest.push(json!({
            "path": target.path.display().to_string(),
            "existed": existed,
            "sha256": hex(&Sha256::digest(out.as_bytes())),
        }));
        applied.push(target.path.display().to_string());
    }
    if applied.is_empty() {
        return Err(ApiError::new(409, "AGENT_NOTHING_TO_APPLY")
            .detail("the agent produced no keys to write for this selection"));
    }
    std::fs::write(
        backup_dir.join("manifest.json"),
        serde_json::to_vec_pretty(&json!({
            "package": package.id,
            "package_name": package.package,
            "version": package.version,
            "agent": preview.agent_id,
            "applied_at": gateway_domain::now_ms(),
            "paths_hash": preview.paths_hash,
            "files": manifest,
        }))
        .unwrap_or_default(),
    )
    .map_err(|_| ApiError::new(500, "AGENT_BACKUP_FAILED"))?;
    // The sidecar is how `restore` finds the backup and the key it must delete.
    let sidecar = sidecar_path(&state, &package.id)?;
    if let Some(parent) = sidecar.parent() {
        std::fs::create_dir_all(parent).map_err(|_| ApiError::new(500, "DATA_DIR_UNAVAILABLE"))?;
    }
    std::fs::write(
        &sidecar,
        serde_json::to_vec_pretty(&json!({
            "key_id": key.key_id,
            "backup": backup_dir.display().to_string(),
            "agent": preview.agent_id,
            "applied_at": gateway_domain::now_ms(),
        }))
        .unwrap_or_default(),
    )
    .map_err(|_| ApiError::new(500, "DATA_DIR_UNAVAILABLE"))?;
    let _ = dir;
    Ok(Json(json!({
        "applied": applied,
        "backup": backup_dir.display().to_string(),
        "key_id": key.key_id,
        "key_created": key.created,
        "notice": real.notice,
    })))
}

pub async fn restore(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
    Json(input): Json<RestoreInput>,
) -> Result<Json<Value>, ApiError> {
    if !input.confirm {
        return Err(ApiError::new(400, "AGENT_CONFIRM_REQUIRED").detail(
            "restore puts the backed-up files back; the request must carry confirm: true",
        ));
    }
    let package = installed_package(&state, &id)?;
    let sidecar = sidecar_path(&state, &package.id)?;
    let raw = std::fs::read_to_string(&sidecar).map_err(|_| {
        ApiError::new(404, "AGENT_NOT_CONNECTED").detail("this package was not applied from here")
    })?;
    let record: Value =
        serde_json::from_str(&raw).map_err(|_| ApiError::new(500, "AGENT_STATE_UNREADABLE"))?;
    let backup = record
        .get("backup")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::new(500, "AGENT_STATE_UNREADABLE"))?;
    let manifest: Value =
        std::fs::read_to_string(std::path::Path::new(backup).join("manifest.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .ok_or_else(|| {
                ApiError::new(404, "AGENT_BACKUP_MISSING")
                    .detail("the backup for this package is gone")
            })?;
    let mut restored = Vec::new();
    let mut removed = Vec::new();
    let mut kept = Vec::new();
    for (index, entry) in manifest
        .get("files")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        let Some(path) = entry.get("path").and_then(Value::as_str) else {
            continue;
        };
        let path = std::path::Path::new(path);
        let existed = entry
            .get("existed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if existed {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "config".into());
            let backup_file = std::path::Path::new(backup).join(format!("{index}-{name}"));
            if std::fs::copy(&backup_file, path).is_ok() {
                restored.push(path.display().to_string());
            }
        } else {
            // A file this gateway created: remove it only while it still holds
            // what was written. Anything the operator changed since is theirs.
            let expected = entry
                .get("sha256")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let current = std::fs::read(path).unwrap_or_default();
            if hex(&Sha256::digest(&current)) == expected {
                if std::fs::remove_file(path).is_ok() {
                    removed.push(path.display().to_string());
                }
            } else {
                kept.push(
                    json!({"path": path.display().to_string(), "reason": "changed_since_apply"}),
                );
            }
        }
    }
    if let Some(key_id) = record.get("key_id").and_then(Value::as_str) {
        let _ = state.store.delete_key(key_id);
    }
    let _ = std::fs::remove_file(&sidecar);
    Ok(Json(
        json!({"restored": restored, "removed": removed, "kept": kept}),
    ))
}

// ---------------------------------------------------------------- preview ---

fn base_url(headers: &HeaderMap, requested: Option<&str>) -> String {
    if let Some(url) = requested.map(str::trim).filter(|url| !url.is_empty()) {
        return url.trim_end_matches('/').to_owned();
    }
    let host = headers
        .get("host")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("127.0.0.1");
    format!("http://{}", host.trim_end_matches('/'))
}

async fn build_preview(
    state: &GatewayContext,
    id: &str,
    base: &str,
    model: Option<&str>,
) -> Result<Preview, ApiError> {
    // Preview uses a placeholder key: the real one is minted at apply time, and
    // the hash covers key *paths*, not values.
    // One token with no spaces, on purpose: the console's sanitizer hides the
    // value that follows `"apiKey":`, and a placeholder with spaces would leave a
    // confusing tail after `[REDACTED]`.
    build_preview_with_key(state, id, base, model, "(created-on-apply)").await
}

async fn build_preview_with_key(
    state: &GatewayContext,
    id: &str,
    base: &str,
    model: Option<&str>,
    token: &str,
) -> Result<Preview, ApiError> {
    let package = installed_package(state, id)?;
    let tarball = state
        .store
        .installed_package_tarball(&package.id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "PACKAGE_NOT_INSTALLED"))?;
    let dir = state
        .data_dir
        .as_deref()
        .map(|root| crate::materialize::package_dir(root, &package.id));
    let models = connect_models(state)?;
    let chosen = model.and_then(|name| {
        models
            .iter()
            .find(|entry| entry.get("id").and_then(Value::as_str) == Some(name))
            .cloned()
    });
    let mut input = json!({
        "gateway": { "url": base, "v1": format!("{base}/v1"), "key": token },
        "models": models,
    });
    if let Some(chosen) = &chosen {
        input["model"] = chosen.clone();
    }
    let answer = tokio::task::spawn_blocking({
        let tarball = tarball.clone();
        let dir = dir.clone();
        let input = input.clone();
        move || crate::provider_host::agent_connect(&tarball, dir.as_deref(), &input)
    })
    .await
    .map_err(|_| ApiError::new(500, "AGENT_HOST_FAILED"))?
    .map_err(|why| ApiError::new(422, "AGENT_CONNECT_FAILED").detail(&why))?;

    let agent = answer.get("agent").cloned().unwrap_or(Value::Null);
    let agent_id = agent
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| {
            ApiError::new(422, "AGENT_MODULE_INVALID")
                .detail("the package does not export an agent id")
        })?;
    let agent_name = agent
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(&agent_id)
        .to_owned();
    let notice = agent
        .get("notice")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let prefix = agent
        .get("prefix")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let mut not_applied = Vec::new();
    for (key, label) in [
        ("library", "library"),
        ("launch", "launch"),
        ("base", "base"),
    ] {
        if agent.get(key).is_some() {
            not_applied.push(format!(
                "{label}: this build does not write it (the agent's {label} settings are left alone)"
            ));
        }
    }
    let mut warnings = Vec::new();
    if agent.get("model").and_then(Value::as_str).is_some() && chosen.is_none() {
        warnings.push("no model selected: only the connection keys are written".to_owned());
    }

    let mut targets = Vec::new();
    // Target 1: the file `connect` writes into.
    if let Some(config) = agent.get("config").and_then(Value::as_str) {
        let declared = agent.get("format").and_then(Value::as_str);
        let mut target = prepare_target(config, declared);
        if let Some(patch) = answer.get("patch").and_then(Value::as_object) {
            let merge: Vec<&str> = agent
                .get("merge")
                .and_then(Value::as_array)
                .map(|list| list.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            for (key, value) in patch {
                if merge.contains(&key.as_str()) {
                    // A merge key contributes its members, not the object: the
                    // user's own members at that path stay.
                    if let Value::Object(members) = value {
                        for (member, member_value) in members {
                            target.changes.push(Change {
                                key: format!("{key}.{member}"),
                                current: None,
                                next: member_value.clone(),
                            });
                        }
                        continue;
                    }
                }
                target.changes.push(Change {
                    key: key.clone(),
                    current: None,
                    next: value.clone(),
                });
            }
        }
        let model_key = agent.get("model").and_then(Value::as_str);
        if let (Some(model_key), Some(chosen)) = (model_key, &chosen) {
            target.changes.push(Change {
                key: model_key.to_owned(),
                current: None,
                next: Value::String(format!(
                    "{prefix}{}",
                    chosen.get("id").and_then(Value::as_str).unwrap_or_default()
                )),
            });
        }
        targets.push(target);
    }
    // Target 2: `startup` keeps the launch model in another file.
    if let Some(startup) = agent.get("startup").and_then(Value::as_object) {
        if let Some(config) = startup.get("config").and_then(Value::as_str) {
            let declared = startup.get("format").and_then(Value::as_str);
            let mut target = prepare_target(config, declared);
            if let (Some(model_key), Some(chosen)) =
                (startup.get("model").and_then(Value::as_str), &chosen)
            {
                target.changes.push(Change {
                    key: model_key.to_owned(),
                    current: None,
                    next: Value::String(format!(
                        "{prefix}{}",
                        chosen.get("id").and_then(Value::as_str).unwrap_or_default()
                    )),
                });
            }
            if let Some(keys) = startup.get("keys").and_then(Value::as_object) {
                for (key, value) in keys {
                    target.changes.push(Change {
                        key: key.clone(),
                        current: None,
                        next: value.clone(),
                    });
                }
            }
            targets.push(target);
        }
    }
    // Fill in each change's current value from the file's own text, so the
    // operator sees what is about to be replaced.
    for target in &mut targets {
        let text = std::fs::read_to_string(&target.path).ok();
        if let Some(text) = text.as_deref() {
            let format = crate::configdoc::Format::of(&target.format, None);
            for change in &mut target.changes {
                let path: Vec<&str> = change.key.split('.').collect();
                change.current = crate::configdoc::read_value(format, text, &path);
            }
        }
        target.changes.sort_by(|a, b| a.key.cmp(&b.key));
        target.changes.dedup_by(|a, b| a.key == b.key);
    }
    let paths_hash = hash_paths(&targets);
    Ok(Preview {
        agent_id,
        agent_name,
        notice,
        targets,
        not_applied,
        warnings,
        paths_hash,
        gateway: json!({ "url": base, "v1": format!("{base}/v1"), "key": token }),
        models: models.clone(),
        model_key: agent
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

fn describe(preview: &Preview, real_key: Option<&str>) -> Value {
    let files: Vec<Value> = preview
        .targets
        .iter()
        .map(|target| {
            json!({
                "path": target.path.display().to_string(),
                "display": target.display,
                "format": target.format,
                "supported": target.supported,
                "reason": target.reason,
                "exists": target.exists,
                "changes": target.changes.iter().map(|change| json!({
                    "key": change.key,
                    "current": change.current,
                    "next": change.next,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    let mut gateway = preview.gateway.clone();
    if let Some(key) = real_key {
        gateway["key"] = Value::String(key.to_owned());
    }
    json!({
        "agent": { "id": preview.agent_id, "name": preview.agent_name },
        "notice": preview.notice,
        "gateway": gateway,
        // The models the agent may be pointed at, so the console can offer a
        // picker instead of asking the operator to type an id.
        "models": preview.models,
        "files": files,
        "paths_hash": preview.paths_hash,
        "not_applied": preview.not_applied,
        "warnings": preview.warnings,
        "model_key": preview.model_key,
    })
}

fn key_paths(preview: &Preview) -> Vec<String> {
    let mut paths = Vec::new();
    for target in &preview.targets {
        for change in &target.changes {
            paths.push(format!("{}|{}", target.path.display(), change.key));
        }
    }
    paths.sort();
    paths
}

fn hash_paths(targets: &[Target]) -> String {
    let mut paths = Vec::new();
    for target in targets {
        for change in &target.changes {
            paths.push(format!("{}|{}", target.path.display(), change.key));
        }
    }
    paths.sort();
    hex(&Sha256::digest(paths.join("\n").as_bytes()))
}

/// Decide whether this build can edit a file, and read what it currently says.
fn prepare_target(config: &str, declared: Option<&str>) -> Target {
    let mut target = Target {
        display: config.to_owned(),
        path: PathBuf::new(),
        format: String::new(),
        supported: false,
        reason: None,
        exists: false,
        changes: Vec::new(),
    };
    let path = match resolve_config_path(config) {
        Ok(path) => path,
        Err(reason) => {
            target.reason = Some(reason);
            return target;
        }
    };
    target.path = path.clone();
    target.exists = path.exists();
    let extension = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    // The file's own name wins; `format` is the fallback magpie documents.
    let format = crate::configdoc::Format::of(&extension, declared);
    target.format = format.name().to_owned();
    if !target.exists {
        target.supported = true;
        return target;
    }
    match std::fs::metadata(&path) {
        Ok(meta) if meta.len() > MAX_CONFIG_BYTES => {
            target.reason = Some("file_too_large".to_owned());
            return target;
        }
        _ => {}
    }
    match std::fs::read_to_string(&path) {
        Ok(text) => match format.parses(&text) {
            Ok(()) => target.supported = true,
            Err(reason) => target.reason = Some(reason.to_owned()),
        },
        Err(_) => target.reason = Some("unreadable".to_owned()),
    }
    target
}

/// Expand `~`, `$VAR`/`${VAR}`, and refuse anything outside the user's home.
///
/// A plugin decides this path, so "outside the home directory" is the boundary
/// that stops a package from pointing the writer at something else entirely.
fn resolve_config_path(raw: &str) -> Result<PathBuf, String> {
    let home = home_dir().ok_or_else(|| "home_directory_unknown".to_owned())?;
    let mut expanded = raw.trim().to_owned();
    if let Some(rest) = expanded
        .strip_prefix("~/")
        .or_else(|| expanded.strip_prefix("~\\"))
    {
        expanded = home.join(rest).display().to_string();
    } else if expanded == "~" {
        expanded = home.display().to_string();
    }
    expanded = expand_vars(&expanded)?;
    let path = PathBuf::from(&expanded);
    if !path.is_absolute() {
        return Err("path_is_not_absolute".to_owned());
    }
    if path
        .components()
        .any(|part| matches!(part, Component::ParentDir))
    {
        return Err("path_has_parent_component".to_owned());
    }
    // Canonicalise the nearest existing ancestor: the file itself may not exist
    // yet, and a symlinked directory is exactly how a path escapes the home.
    let mut ancestor = path.clone();
    while !ancestor.exists() {
        if !ancestor.pop() {
            break;
        }
    }
    let real = std::fs::canonicalize(&ancestor).map_err(|_| "path_unreadable".to_owned())?;
    let real_home = std::fs::canonicalize(&home).unwrap_or(home);
    if !real.starts_with(&real_home) {
        return Err("path_outside_home".to_owned());
    }
    Ok(path)
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

fn expand_vars(text: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(index) = rest.find('$') {
        out.push_str(&rest[..index]);
        let after = &rest[index + 1..];
        let (name, tail) = if let Some(after) = after.strip_prefix('{') {
            match after.find('}') {
                Some(end) => (&after[..end], &after[end + 1..]),
                None => return Err("unterminated_variable".to_owned()),
            }
        } else {
            let end = after
                .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                .unwrap_or(after.len());
            (&after[..end], &after[end..])
        };
        if name.is_empty() {
            return Err("empty_variable".to_owned());
        }
        let value = std::env::var(name).map_err(|_| format!("unknown_variable: {name}"))?;
        out.push_str(&value);
        rest = tail;
    }
    out.push_str(rest);
    Ok(out)
}

fn write_atomically(path: &std::path::Path, contents: &str) -> Result<(), ApiError> {
    let parent = path
        .parent()
        .ok_or_else(|| ApiError::new(500, "AGENT_WRITE_FAILED"))?;
    if !parent.exists() {
        std::fs::create_dir_all(parent).map_err(|_| ApiError::new(500, "AGENT_WRITE_FAILED"))?;
    }
    let temp = parent.join(format!(
        ".{}.gateway-tmp",
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "config".into())
    ));
    std::fs::write(&temp, contents).map_err(|_| ApiError::new(500, "AGENT_WRITE_FAILED"))?;
    std::fs::rename(&temp, path).map_err(|_| {
        let _ = std::fs::remove_file(&temp);
        ApiError::new(500, "AGENT_WRITE_FAILED")
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn installed_package(state: &GatewayContext, id: &str) -> Result<InstalledPackage, ApiError> {
    state
        .store
        .installed_packages()
        .map_err(ApiError::storage)?
        .into_iter()
        .find(|package| package.id == id)
        .ok_or_else(|| ApiError::new(404, "PACKAGE_NOT_INSTALLED"))
}

struct AgentKey {
    key_id: String,
    token: String,
    created: bool,
}

/// The key the agent's config carries: one per package, rotated on every apply so
/// a token that leaked into an old config copy stops working.
fn ensure_agent_key(
    state: &GatewayContext,
    package: &InstalledPackage,
    preview: &Preview,
) -> Result<AgentKey, ApiError> {
    let sidecar = sidecar_path(state, &package.id)?;
    let existing = std::fs::read_to_string(&sidecar)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| {
            value
                .get("key_id")
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
    if let Some(key_id) = existing {
        if let Some((_, token)) = state.store.rotate_key(&key_id).map_err(ApiError::storage)? {
            return Ok(AgentKey {
                key_id,
                token,
                created: false,
            });
        }
    }
    let (key, token) = state
        .store
        .create_key(&format!("agent-{}", preview.agent_id))
        .map_err(ApiError::storage)?;
    Ok(AgentKey {
        key_id: key.id,
        token,
        created: true,
    })
}

fn sidecar_path(state: &GatewayContext, package_id: &str) -> Result<PathBuf, ApiError> {
    let root = state
        .data_dir
        .clone()
        .ok_or_else(|| ApiError::new(500, "DATA_DIR_UNAVAILABLE"))?;
    Ok(root.join("agents").join(format!("{package_id}.json")))
}

/// The model list `connect` receives, shaped the way magpie describes it.
fn connect_models(state: &GatewayContext) -> Result<Vec<Value>, ApiError> {
    let mut models: Vec<Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for connection in state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?
    {
        let approved = |capability: &str| {
            connection
                .capabilities
                .iter()
                .any(|value| value == capability)
        };
        if !connection.enabled
            || !approved("chat")
            || !approved("models")
            || !crate::routes::connection_has_credential(state, &connection)
        {
            continue;
        }
        for model in state
            .store
            .provider_connection_models(&connection.id)
            .unwrap_or_default()
        {
            if !seen.insert(model.model.clone()) {
                continue;
            }
            let mut entry = Map::new();
            entry.insert("id".into(), Value::String(model.model.clone()));
            entry.insert(
                "name".into(),
                Value::String(
                    model
                        .display_name
                        .clone()
                        .unwrap_or_else(|| model.model.clone()),
                ),
            );
            if let Some(context) = model.context_window {
                entry.insert("context".into(), Value::from(context));
            }
            if let Some(output) = model.max_output_tokens {
                entry.insert("output".into(), Value::from(output));
            }
            if model.modalities.iter().any(|mode| mode == "image") {
                entry.insert("images".into(), Value::Bool(true));
            }
            models.push(Value::Object(entry));
            if models.len() >= MAX_MODELS_FOR_CONNECT {
                return Ok(models);
            }
        }
    }
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_outside_the_home_directory_is_refused() {
        let home = home_dir().expect("a test user has a home");
        let inside = resolve_config_path("~/.gateway-next-agent-test.json");
        assert!(inside.is_ok(), "{inside:?}");
        assert!(inside.unwrap().starts_with(&home));
        // `/` is outside every home directory on both platforms we build for.
        assert!(resolve_config_path("/etc/passwd").is_err());
        assert!(resolve_config_path("relative/path.json").is_err());
        assert!(resolve_config_path("~/../../etc/passwd").is_err());
    }

    #[test]
    fn variables_are_expanded_and_unknown_ones_refused() {
        let expanded = expand_vars("a/${__GATEWAY_TEST_VAR__}/b").unwrap_err();
        assert_eq!(expanded, "unknown_variable: __GATEWAY_TEST_VAR__");
        std::env::set_var("__GATEWAY_TEST_VAR__", "xyz");
        assert_eq!(
            expand_vars("a/${__GATEWAY_TEST_VAR__}/b").unwrap(),
            "a/xyz/b"
        );
        std::env::remove_var("__GATEWAY_TEST_VAR__");
    }

    #[test]
    fn every_documented_format_is_editable_and_an_unparsable_toml_is_refused() {
        for (path, format) in [
            ("~/.gateway-next-agent-test.yml", "yaml"),
            ("~/.gateway-next-agent-test.yaml", "yaml"),
            ("~/.gateway-next-agent-test.toml", "toml"),
            ("~/.gateway-next-agent-test.env", "env"),
        ] {
            let target = prepare_target(path, None);
            assert!(target.supported, "{path} must be editable");
            assert_eq!(target.format, format, "{path}");
            assert!(!target.exists);
        }
        // A declared format wins when the file's name says nothing.
        assert_eq!(
            prepare_target("~/.gateway-next-agent-test.conf", Some("yaml")).format,
            "yaml"
        );
        // An existing TOML file that does not parse is left alone, as the
        // reference documents.
        let dir = tempfile::tempdir().unwrap();
        let broken = dir.path().join("broken.toml");
        std::fs::write(&broken, "this is not = [ toml").unwrap();
        let target = prepare_target(&broken.display().to_string(), None);
        assert!(!target.supported);
        assert_eq!(target.reason.as_deref(), Some("unparsable_toml"));
        // A missing JSON file is writable: that is a fresh config.
        let json = prepare_target("~/.gateway-next-agent-test-new.json", None);
        assert!(json.supported);
        assert!(!json.exists);
    }
}
