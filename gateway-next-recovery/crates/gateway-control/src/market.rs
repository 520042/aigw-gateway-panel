//! Community plugin registry: discovery only, never execution.
//!
//! The registry is a JSON document published by the community. This module
//! fetches it from a single **operator-configured** address, validates its shape,
//! and caches the raw payload so an offline gateway can still browse. It never
//! downloads a package or runs plugin code: discovery is not installation.
use crate::packages::{
    DEFAULT_DIST_BASE, DEFAULT_DIST_MIRROR, DEFAULT_NPM_MIRROR, DEFAULT_REGISTRY,
};
use crate::{ApiError, GatewayContext};
use axum::{extract::State, Json};
use gateway_domain::now_ms;
use gateway_storage::market::MarketCache;
use serde::Deserialize;
use serde_json::{json, Value};

/// Where the registry comes from when the operator has not set
/// `GATEWAY_MARKET_URL`. Read-only community data; installation is separate.
pub const DEFAULT_MARKET_URL: &str =
    "https://raw.githubusercontent.com/magpie-community/plugins/main/registry.json";
const MAX_REGISTRY_BYTES: usize = 2 * 1024 * 1024;
const STALE_AFTER_MS: u64 = 24 * 60 * 60 * 1000;

fn market_url() -> Option<String> {
    match std::env::var("GATEWAY_MARKET_URL") {
        Ok(value) if value.trim().is_empty() => None,
        Ok(value) => Some(value.trim().to_owned()),
        Err(_) => Some(DEFAULT_MARKET_URL.to_owned()),
    }
}

fn shape(state: &GatewayContext, cache: Option<MarketCache>) -> Value {
    let configured = market_url().is_some();
    let Some(cache) = cache else {
        return json!({
            "configured": configured,
            "source_url": market_url(),
            "fetched_at": Value::Null,
            "stale": true,
            "never_fetched": true,
            "entries": [],
        });
    };
    let stale = now_ms().saturating_sub(cache.fetched_at) > STALE_AFTER_MS;
    let registry: Value = serde_json::from_str(&cache.payload).unwrap_or(Value::Null);
    let entries: Vec<Value> = registry
        .get("plugins")
        .and_then(Value::as_array)
        .map(|plugins| {
            plugins
                .iter()
                .filter_map(|entry| shape_entry(state, entry))
                .collect()
        })
        .unwrap_or_default();
    json!({
        "configured": configured,
        "source_url": cache.source_url,
        "fetched_at": cache.fetched_at,
        "stale": stale,
        "never_fetched": false,
        "entries": entries,
    })
}

/// One registry row, with this project's compatibility judgement attached.
///
/// `category` is derived from the registry's own fields: `providers` means an
///接入源 plugin; `kind` names the other Magpie plugin types. `runnable` is
/// deliberately always false until the compatibility runtime exists.
fn shape_entry(state: &GatewayContext, entry: &Value) -> Option<Value> {
    let package = entry.get("package")?.as_str()?.trim();
    let name = entry.get("name")?.as_str()?.trim();
    if package.is_empty() || name.is_empty() {
        return None;
    }
    let providers: Vec<String> = entry
        .get("providers")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let kind = entry.get("kind").and_then(Value::as_str);
    let category = if !providers.is_empty() {
        "provider"
    } else {
        kind.unwrap_or("other")
    };
    let known: Vec<&String> = providers
        .iter()
        .filter(|id| state.providers.get(id).is_some())
        .collect();
    Some(json!({
        "package": package,
        "name": name,
        "category": category,
        "providers": providers,
        "known_provider_ids": known,
        "summary": entry.get("summary").cloned().unwrap_or(Value::Null),
        "icon": entry.get("icon").cloned().unwrap_or(Value::Null),
        "community": entry.get("community").and_then(Value::as_bool).unwrap_or(false),
        // The registry spells `replaces` as one string; the console treats it as
        // a list. Normalizing here keeps a `.map` in the UI from walking a string.
        "replaces": match entry.get("replaces") {
            Some(Value::String(id)) => json!([id]),
            Some(Value::Array(ids)) => Value::Array(ids.clone()),
            _ => Value::Null,
        },
        "license": entry.get("license").cloned().unwrap_or(Value::Null),
        "withdrawn": entry.get("withdrawn").and_then(Value::as_bool).unwrap_or(false),
        // Every magpie plugin kind is installable. Discovery is not compatibility:
        // a provider still needs its package/runtime contract verified before it
        // may be enabled.
        "supported": matches!(category, "provider" | "tools" | "page" | "middleware" | "agent" | "search" | "routing"),
        // A page package runs: sandboxed frame, bridge, optional local service.
        // An agent package is listed but its runtime is not executed.
        "runnable": crate::provider_host::host_available()
            && matches!(category, "provider" | "tools" | "middleware" | "search" | "page"),
        "blocked_reason": match category {
            "agent" => "PLUGIN_AGENT_RUNTIME_NOT_EXECUTED",
            "routing" => "PLUGIN_ROUTING_STRATEGY_NOT_EXECUTED",
            _ if !crate::provider_host::host_available() => "PROVIDER_HOST_UNAVAILABLE",
            _ => "NONE",
        },
    }))
}

pub async fn list(State(state): State<GatewayContext>) -> Result<Json<Value>, ApiError> {
    let cache = state.store.market_cache().map_err(ApiError::storage)?;
    Ok(Json(shape(&state, cache)))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MirrorInput {
    pub on: bool,
}

/// The persisted 「国内镜像」 switch and the addresses it currently selects.
pub async fn mirror(State(state): State<GatewayContext>) -> Result<Json<Value>, ApiError> {
    let on = state.store.market_mirror().map_err(ApiError::storage)?;
    Ok(Json(mirror_view(on)))
}

pub async fn update_mirror(
    State(state): State<GatewayContext>,
    Json(input): Json<MirrorInput>,
) -> Result<Json<Value>, ApiError> {
    state
        .store
        .set_market_mirror(input.on)
        .map_err(ApiError::storage)?;
    // The catalogue and npm stats were fetched from the previous side; do not
    // let them answer as if they came from the new one.
    stats_cache().lock().unwrap().take();
    Ok(Json(mirror_view(input.on)))
}

fn mirror_view(on: bool) -> Value {
    let npm_registry = if on {
        env_or("GATEWAY_NPM_MIRROR", DEFAULT_NPM_MIRROR)
    } else {
        env_or("GATEWAY_NPM_REGISTRY", DEFAULT_REGISTRY)
    };
    let dist_base = if on {
        env_or("GATEWAY_PLUGIN_DIST_MIRROR", DEFAULT_DIST_MIRROR)
    } else {
        env_or("GATEWAY_PLUGIN_DIST_URL", DEFAULT_DIST_BASE)
    };
    json!({
        "on": on,
        "npm_registry": npm_registry,
        "dist_base": dist_base,
        "source": if on { "mirror" } else { "primary" },
    })
}

fn env_or(key: &str, fallback: &str) -> String {
    std::env::var(key)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}

/// Fetch the configured registry, validate it, and replace the cache.
///
/// A failed fetch keeps the old cache: an offline gateway must still show the
/// last valid catalogue, with `stale: true`.
///
/// The primary is raw.githubusercontent, which took 69 s for the tagged file on
/// the same line where the mirror took two. A 15-second total timeout therefore
/// made this request fail on every slow network — the visible symptom was a red
/// banner over a perfectly good cached catalogue. The timeout is split the same
/// way it is for the tagged catalogue, and the mirror is tried as a fallback.
pub async fn refresh(State(state): State<GatewayContext>) -> Result<Json<Value>, ApiError> {
    let Some(url) = market_url() else {
        return Err(ApiError::new(503, "MARKET_DISABLED"));
    };
    let parsed = reqwest::Url::parse(&url)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"));
    if parsed.is_none() {
        return Err(ApiError::new(500, "MARKET_URL_INVALID"));
    }
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(120))
        // The address is operator-configured; a redirect could still send it to
        // an internal host, so redirects are refused rather than followed.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| ApiError::new(500, "MARKET_CLIENT_UNAVAILABLE"))?;
    let mirrors = registry_mirrors(&state, &url);
    let mut last_error = None;
    for candidate in std::iter::once(url.clone()).chain(mirrors) {
        match fetch_registry(&client, &candidate).await {
            Ok(payload) => {
                let fetched_at = now_ms();
                state
                    .store
                    .save_market_cache(&payload, &candidate, fetched_at)
                    .map_err(ApiError::storage)?;
                return Ok(Json(shape(
                    &state,
                    Some(MarketCache {
                        payload,
                        source_url: candidate,
                        fetched_at,
                    }),
                )));
            }
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.unwrap_or_else(|| ApiError::new(502, "MARKET_REFRESH_FAILED")))
}

/// The same document from a mirror: jsDelivr's copy of the same repository.
///
/// Only built when the URL is the default community one, so an operator who
/// pointed `GATEWAY_MARKET_URL` somewhere else is never second-guessed.
fn registry_mirrors(state: &GatewayContext, url: &str) -> Vec<String> {
    if std::env::var("GATEWAY_MARKET_URL").is_ok() || url != DEFAULT_MARKET_URL {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Ok(explicit) = std::env::var("GATEWAY_MARKET_MIRROR") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_owned());
        }
    }
    // jsDelivr serves the same repository and is reachable where
    // raw.githubusercontent is not. The mirror switch does not have to be on: a
    // failed primary is a transport problem, not a source preference.
    out.push("https://cdn.jsdelivr.net/gh/magpie-community/plugins@main/registry.json".to_owned());
    let _ = state;
    out
}

async fn fetch_registry(client: &reqwest::Client, url: &str) -> Result<String, ApiError> {
    let response =
        client.get(url).send().await.map_err(|error| {
            ApiError::new(502, "MARKET_REFRESH_FAILED").detail(&error.to_string())
        })?;
    if !response.status().is_success() {
        return Err(ApiError::new(502, "MARKET_REFRESH_FAILED")
            .detail(&format!("upstream status {}", response.status())));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_REGISTRY_BYTES as u64)
    {
        return Err(ApiError::new(502, "MARKET_REGISTRY_TOO_LARGE"));
    }
    let payload = response
        .text()
        .await
        .map_err(|error| ApiError::new(502, "MARKET_REFRESH_FAILED").detail(&error.to_string()))?;
    if payload.len() > MAX_REGISTRY_BYTES {
        return Err(ApiError::new(502, "MARKET_REGISTRY_TOO_LARGE"));
    }
    let registry: Value = serde_json::from_str(&payload)
        .map_err(|_| ApiError::new(502, "MARKET_REGISTRY_INVALID"))?;
    let plugins = registry
        .get("plugins")
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::new(502, "MARKET_REGISTRY_INVALID"))?;
    if plugins
        .iter()
        .any(|entry| entry.get("package").and_then(Value::as_str).is_none())
    {
        return Err(ApiError::new(502, "MARKET_REGISTRY_INVALID"));
    }
    Ok(payload)
}

// ---------------------------------------------------------------------------
// Market statistics (npm search, cached)
// ---------------------------------------------------------------------------

const STATS_TTL_MS: u64 = 60 * 60 * 1000;
const STATS_RETRY_MS: u64 = 5 * 60 * 1000;
const MAX_STATS_BYTES: usize = 8 * 1024 * 1024;

struct StatsCache {
    fetched_at: u64,
    available: bool,
    packages: Value,
}

fn stats_cache() -> &'static std::sync::Mutex<Option<StatsCache>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Option<StatsCache>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(None))
}

fn registry_package_names(state: &GatewayContext) -> Vec<String> {
    let Ok(Some(cache)) = state.store.market_cache() else {
        return Vec::new();
    };
    let Ok(registry) = serde_json::from_str::<Value>(&cache.payload) else {
        return Vec::new();
    };
    registry
        .get("plugins")
        .and_then(Value::as_array)
        .map(|plugins| {
            plugins
                .iter()
                .filter_map(|entry| entry.get("package").and_then(Value::as_str))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// The npm search endpoint for the current mirror selection. npmmirror serves
/// the same `/-/v1/search` shape; an explicit override still wins.
fn npm_search_url(state: &GatewayContext) -> String {
    let on = state.store.market_mirror().unwrap_or(false);
    if on {
        if let Ok(value) = std::env::var("GATEWAY_NPM_SEARCH_MIRROR") {
            if !value.trim().is_empty() {
                return value;
            }
        }
        let mirror = env_or("GATEWAY_NPM_MIRROR", DEFAULT_NPM_MIRROR);
        return format!("{}/-/v1/search", mirror.trim_end_matches('/'));
    }
    env_or(
        "GATEWAY_NPM_SEARCH_URL",
        "https://registry.npmjs.org/-/v1/search",
    )
}

/// npm's search index carries weekly downloads, the latest version and the
/// repository, so one or two queries cover the catalogue without asking npm
/// once per package. This is discovery metadata only: installs still ask for
/// the exact version and verify its tarball.
pub async fn stats(State(state): State<GatewayContext>) -> Json<Value> {
    {
        let cache = stats_cache().lock().unwrap();
        if let Some(cached) = cache.as_ref() {
            let ttl = if cached.available {
                STATS_TTL_MS
            } else {
                STATS_RETRY_MS
            };
            if now_ms().saturating_sub(cached.fetched_at) < ttl {
                return Json(render_stats(cached));
            }
        }
    }
    let names = registry_package_names(&state);
    if names.is_empty() {
        return Json(json!({ "available": false, "fetched_at": Value::Null, "packages": {} }));
    }
    let wanted: std::collections::HashSet<&str> = names.iter().map(String::as_str).collect();
    let mut merged: std::collections::BTreeMap<String, Value> = std::collections::BTreeMap::new();
    let base = npm_search_url(&state);
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build();
    if let Ok(client) = client {
        // The three queries are independent; asking them one after another made
        // the first Discover open wait up to three timeouts on a slow line.
        let (first, second, third) = tokio::join!(
            npm_search(&client, &base, "magpie"),
            npm_search(&client, &base, "keywords:opencode-plugin"),
            npm_search(&client, &base, "keywords:magpie-plugin"),
        );
        for objects in [first, second, third].into_iter().flatten() {
            for object in objects {
                let Some(package) = object
                    .get("package")
                    .and_then(|p| p.get("name"))
                    .and_then(Value::as_str)
                else {
                    continue;
                };
                if !wanted.contains(package) {
                    continue;
                }
                let downloads = object.get("downloads").cloned().unwrap_or(Value::Null);
                let entry = json!({
                    "weekly_downloads": downloads.get("weekly").cloned().unwrap_or(Value::Null),
                    "monthly_downloads": downloads.get("monthly").cloned().unwrap_or(Value::Null),
                    "version": object.get("package").and_then(|p| p.get("version")).cloned().unwrap_or(Value::Null),
                    "publisher": object.get("package").and_then(|p| p.get("publisher")).and_then(|p| p.get("username")).cloned().unwrap_or(Value::Null),
                    "repository": object.get("package").and_then(|p| p.get("links")).and_then(|p| p.get("repository")).cloned().unwrap_or(Value::Null),
                    "updated": object.get("package").and_then(|p| p.get("date")).cloned().unwrap_or(Value::Null),
                });
                merged.insert(package.to_owned(), entry);
            }
        }
    }
    let available = !merged.is_empty();
    let cache = StatsCache {
        fetched_at: now_ms(),
        available,
        packages: Value::Object(merged.into_iter().collect()),
    };
    let rendered = render_stats(&cache);
    *stats_cache().lock().unwrap() = Some(cache);
    Json(rendered)
}

fn render_stats(cache: &StatsCache) -> Value {
    json!({
        "available": cache.available,
        "fetched_at": cache.fetched_at,
        "packages": cache.packages,
    })
}

async fn npm_search(client: &reqwest::Client, base: &str, query: &str) -> Option<Vec<Value>> {
    let mut url = reqwest::Url::parse(base).ok()?;
    url.query_pairs_mut()
        .append_pair("text", query)
        .append_pair("size", "250");
    let response = client.get(url).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_STATS_BYTES as u64)
    {
        return None;
    }
    let body = response.text().await.ok()?;
    if body.len() > MAX_STATS_BYTES {
        return None;
    }
    let value: Value = serde_json::from_str(&body).ok()?;
    value.get("objects").and_then(Value::as_array).cloned()
}

// ---------------------------------------------------------------------------
// GitHub tagged catalogue (discovery only)
// ---------------------------------------------------------------------------

const DEFAULT_TAGGED_URL: &str =
    "https://raw.githubusercontent.com/magpie-community/plugins/dist/tagged.json";
const MAX_TAGGED_BYTES: usize = 12 * 1024 * 1024;
const TAGGED_TTL_MS: u64 = 60 * 60 * 1000;
/// How long a failed fetch is remembered before trying again. The tagged file is
/// ~8 MB and its host ranges from two seconds to two minutes on the same line,
/// so retrying on every panel mount would keep the operator waiting on a request
/// that just timed out. One attempt per five minutes is enough to notice recovery.
const TAGGED_RETRY_MS: u64 = 5 * 60 * 1000;
/// Connecting must be quick; reading the body may take much longer. A single
/// 30-second total was the reason a healthy-but-slow read surfaced as
/// `MARKET_TAGGED_FAILED`: curl fetched the same file in 2 s and in 118 s.
const TAGGED_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const TAGGED_TOTAL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

struct TaggedCache {
    /// The source set this copy came from, joined. Cached against it, not just
    /// the clock: switching the mirror must not keep serving the previous source
    /// for an hour, and a cache keyed only by time would do exactly that.
    key: String,
    /// The address that actually answered.
    url: String,
    fetched_at: u64,
    generated: Value,
    plugins: Value,
    /// Set when the last fetch failed: `plugins` then holds the last good copy
    /// (possibly loaded from disk) and this says why it could not be refreshed.
    error: Option<String>,
}

fn tagged_cache() -> &'static std::sync::Mutex<Option<TaggedCache>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Option<TaggedCache>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(None))
}

/// Trim one raw catalogue document into the fields the console draws.
///
/// Data-URI icons are dropped: a single one is larger than the whole rest of the
/// row and the grid never shows them inline.
fn trim_tagged(value: &Value) -> Option<(Value, Value)> {
    let plugins = value.get("plugins").and_then(Value::as_array)?;
    let mut trimmed = Vec::new();
    for entry in plugins {
        let Some(spec) = entry.get("spec").and_then(Value::as_str) else {
            continue;
        };
        let package = entry
            .get("package")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .or_else(|| spec.strip_prefix("npm:"))
            .unwrap_or(spec);
        let icon = entry
            .get("icon")
            .and_then(Value::as_str)
            .filter(|value| !value.starts_with("data:"));
        trimmed.push(json!({
            "spec": spec,
            "package": package,
            "repo": entry.get("repo").cloned().unwrap_or(Value::Null),
            "owner": entry.get("owner").cloned().unwrap_or(Value::Null),
            "stars": entry.get("stars").cloned().unwrap_or(Value::Null),
            "pushed": entry.get("pushed").cloned().unwrap_or(Value::Null),
            "license": entry.get("license").cloned().unwrap_or(Value::Null),
            "description": entry.get("description").cloned().unwrap_or(Value::Null),
            "kind": entry.get("kind").cloned().unwrap_or(Value::Null),
            "icon": icon,
        }));
    }
    Some((
        value.get("generated").cloned().unwrap_or(Value::Null),
        Value::Array(trimmed),
    ))
}

/// The community's GitHub-tagged catalogue (`dist/tagged.json`).
///
/// Three layers, in order: the in-memory copy, the copy on disk, then the
/// network. The disk layer is what makes this usable — the file is ~8 MB and its
/// host is slow and jittery, so an in-memory-only cache meant every restart
/// re-downloaded it and every slow read showed an error instead of the catalogue
/// the gateway already had. A failed refresh keeps the last good copy and reports
/// the failure beside it rather than replacing it.
///
/// It is discovery metadata; every install still goes through the exact-version
/// npm/dist path and its integrity checks.
pub async fn tagged(State(state): State<GatewayContext>) -> Result<Json<Value>, ApiError> {
    let sources = tagged_sources(&state);
    let key = sources.join("|");
    if let Some(rendered) = cached_tagged(&key, TAGGED_TTL_MS) {
        return Ok(Json(rendered));
    }
    // Try each address in order and keep the first that answers. The primary is
    // raw.githubusercontent, which took 69 s for this file on the same line where
    // jsDelivr took 2 s; asking them in sequence turns a slow host into a slow
    // panel, asking only the first turns it into a failure.
    let mut failure = String::from("no source configured");
    for url in &sources {
        match fetch_tagged(url).await {
            Ok((payload, generated, plugins)) => {
                let fetched_at = now_ms();
                // Persisting is best-effort: a full disk must not hide a
                // catalogue that is already in memory.
                let _ = state.store.save_tagged_cache(&payload, url, fetched_at);
                let cache = TaggedCache {
                    key,
                    url: url.clone(),
                    fetched_at,
                    generated,
                    plugins,
                    error: None,
                };
                let rendered = tagged_view(&cache);
                *tagged_cache().lock().unwrap() = Some(cache);
                return Ok(Json(rendered));
            }
            Err(error) => failure = format!("{url}: {error}"),
        }
    }
    // Serve the last good copy with the failure attached, and remember the
    // failure for `TAGGED_RETRY_MS` so the next open does not wait again.
    if let Some(mut stale) = load_tagged_from_disk(&state) {
        stale.key = key;
        stale.error = Some(failure.clone());
        stale.fetched_at = now_ms();
        let rendered = tagged_view(&stale);
        *tagged_cache().lock().unwrap() = Some(stale);
        return Ok(Json(rendered));
    }
    Err(ApiError::new(502, "MARKET_TAGGED_FAILED").detail(&failure))
}

/// The in-memory copy, if it came from this source set and is younger than the
/// TTL. A cached *failure* is returned too: it carries the last good plugins, and
/// retrying immediately is what made a slow host look like a broken endpoint.
fn cached_tagged(key: &str, ttl: u64) -> Option<Value> {
    let cache = tagged_cache().lock().unwrap();
    let cached = cache.as_ref().filter(|cached| cached.key == key)?;
    let ttl = if cached.error.is_some() {
        TAGGED_RETRY_MS
    } else {
        ttl
    };
    (now_ms().saturating_sub(cached.fetched_at) < ttl).then(|| tagged_view(cached))
}

fn load_tagged_from_disk(state: &GatewayContext) -> Option<TaggedCache> {
    let cache = state.store.tagged_cache().ok()??;
    let value: Value = serde_json::from_str(&cache.payload).ok()?;
    let (generated, plugins) = trim_tagged(&value)?;
    Some(TaggedCache {
        key: String::new(),
        url: cache.source_url,
        fetched_at: cache.fetched_at,
        generated,
        plugins,
        error: None,
    })
}

/// The addresses to try, in order, for the tagged catalogue.
///
/// Mirrors `packages::dist_bases`: with the 「国内镜像」 switch on, the mirror is
/// tried first and the primary second; with it off, the configured address first
/// and the mirror (if one was configured explicitly) second. The explicit
/// `GATEWAY_MARKET_TAGGED_MIRROR` / `GATEWAY_MARKET_TAGGED_URL` overrides replace
/// the corresponding end of the list rather than the whole list, so an operator
/// who only names a mirror still gets the primary as a fallback.
fn tagged_sources(state: &GatewayContext) -> Vec<String> {
    let primary = std::env::var("GATEWAY_MARKET_TAGGED_URL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_TAGGED_URL.to_owned());
    let mirror = std::env::var("GATEWAY_MARKET_TAGGED_MIRROR")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            std::env::var("GATEWAY_PLUGIN_DIST_MIRROR")
                .ok()
                .filter(|value| !value.trim().is_empty())
                .map(|base| format!("{}/tagged.json", base.trim_end_matches('/')))
        })
        .or_else(|| {
            // The switch selects the same jsDelivr copy the dist packages use.
            // Falling back to raw.githubusercontent here was why a mirrored
            // deployment still waited on the slow host.
            state
                .store
                .market_mirror()
                .unwrap_or(false)
                .then(|| format!("{}/tagged.json", DEFAULT_DIST_MIRROR.trim_end_matches('/')))
        });
    let on = state.store.market_mirror().unwrap_or(false);
    let mut sources = Vec::with_capacity(2);
    match (on, mirror) {
        (true, Some(mirror)) => sources.extend([mirror, primary]),
        (true, None) => sources.push(primary),
        (false, Some(mirror)) => sources.extend([primary, mirror]),
        (false, None) => sources.push(primary),
    }
    sources.dedup();
    sources
}

/// Download and validate the catalogue. Returns the raw payload (for the disk
/// cache) beside the trimmed fields, so the parse happens once.
async fn fetch_tagged(url: &str) -> Result<(String, Value, Value), String> {
    let client = reqwest::Client::builder()
        .connect_timeout(TAGGED_CONNECT_TIMEOUT)
        .timeout(TAGGED_TOTAL_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "client unavailable".to_owned())?;
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        return Err(format!("upstream status {}", response.status()));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_TAGGED_BYTES as u64)
    {
        return Err("catalogue is larger than the 12 MB limit".to_owned());
    }
    let body = response.text().await.map_err(|error| error.to_string())?;
    if body.len() > MAX_TAGGED_BYTES {
        return Err("catalogue is larger than the 12 MB limit".to_owned());
    }
    let value: Value = serde_json::from_str(&body).map_err(|_| "invalid JSON".to_owned())?;
    let (generated, plugins) = trim_tagged(&value).ok_or_else(|| "no plugins array".to_owned())?;
    Ok((body, generated, plugins))
}

fn tagged_view(cache: &TaggedCache) -> Value {
    json!({
        "available": true,
        "generated": cache.generated,
        "fetched_at": cache.fetched_at,
        // Which address answered. Useful when the mirror switch is on: the
        // operator can see whether the fast copy or the fallback served this.
        "source_url": cache.url,
        // Present only when the last refresh failed and this is the previous
        // copy. The console says so instead of presenting it as current.
        "error": cache.error,
        "plugins": cache.plugins,
    })
}
