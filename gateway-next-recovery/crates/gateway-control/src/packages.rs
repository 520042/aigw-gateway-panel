//! Community package intake: identity, integrity and versions, no execution.
//!
//! This is M2. It answers one question — "is this exact tarball the one the
//! registry published for this package and version?" — and records the answer.
//! It never runs lifecycle scripts, never loads plugin code, and never routes a
//! request. A verified package is still `runnable: false` until the controlled
//! runtime exists (M3).
use crate::{ApiError, GatewayContext};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Json,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use futures_util::{stream, StreamExt};
use gateway_domain::{new_id, now_ms};
use gateway_storage::packages::{InstalledPackage, PackageSwitch};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256, Sha512};
use std::{collections::BTreeSet, io::Read, time::Duration};

pub(crate) const DEFAULT_REGISTRY: &str = "https://registry.npmjs.org";
/// The mirror the persisted 「国内镜像」 switch selects when no explicit
/// `GATEWAY_NPM_MIRROR` is configured. It is still validated like any registry.
pub(crate) const DEFAULT_NPM_MIRROR: &str = "https://registry.npmmirror.com";
/// Community dist branch: the only source for packages npm does not have.
pub(crate) const DEFAULT_DIST_BASE: &str =
    "https://raw.githubusercontent.com/magpie-community/plugins/dist/";
/// The dist copy the 「国内镜像」 switch uses when no explicit
/// `GATEWAY_PLUGIN_DIST_MIRROR` is configured.
pub(crate) const DEFAULT_DIST_MIRROR: &str =
    "https://cdn.jsdelivr.net/gh/magpie-community/plugins@dist/";
const MAX_DIST_INDEX_BYTES: usize = 16 * 1024 * 1024;
const MAX_METADATA_BYTES: usize = 256 * 1024;
const MAX_TARBALL_BYTES: usize = 8 * 1024 * 1024;
/// A repository archive is the whole repository: screenshots, docs and assets
/// included. 8 MB rejected `magpie-workbuddy-plus` at 8.46 MB, and a repository
/// is something the operator named explicitly, so the ceiling is higher than an
/// npm tarball's while the extracted bounds below still apply.
const MAX_REPO_ARCHIVE_BYTES: usize = 64 * 1024 * 1024;
const MAX_EXTRACTED_BYTES: u64 = 256 * 1024 * 1024;
const MAX_FILES: usize = 4096;
const MAX_MANIFEST_BYTES: usize = 256 * 1024;
const MAX_NAME_BYTES: usize = 214;
const MAX_VERSION_BYTES: usize = 64;

#[derive(Debug)]
pub(crate) struct PackageError {
    status: u16,
    code: &'static str,
    detail: Option<String>,
}

impl PackageError {
    pub(crate) fn new(status: u16, code: &'static str) -> Self {
        Self {
            status,
            code,
            detail: None,
        }
    }

    pub(crate) fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub(crate) fn api(self) -> ApiError {
        let mut error = ApiError::new(self.status, self.code);
        if let Some(detail) = self.detail {
            error = error.detail(&detail);
        }
        error
    }
}

#[derive(Debug, Deserialize)]
pub struct InstallInput {
    pub package: String,
    /// The exact version, or — when `spec` names a GitHub repository — the
    /// commit the caller last saw. An empty value with a `spec` means "resolve
    /// the default branch now".
    #[serde(default)]
    pub version: String,
    /// A `github:owner/repo[#ref]` spec. When present the tarball comes from
    /// the repository itself, not from npm or the community dist branch: those
    /// 511 tagged packages are published nowhere else.
    #[serde(default)]
    pub spec: Option<String>,
    /// Explicit consent to install a package the community registry does not
    /// list. The package is still an exact, integrity-verified tarball; the
    /// console warns that it is unreviewed and does not auto-enable it.
    #[serde(default)]
    pub allow_unlisted: bool,
}

#[derive(Debug, Default, Deserialize)]
pub struct RollbackInput {
    /// Explicit target. When omitted, the newest other installed version is used.
    pub version: Option<String>,
}

#[derive(Debug)]
struct VersionMetadata {
    integrity: String,
    tarball: String,
    has_install_scripts: bool,
}

#[derive(Debug)]
struct Inspected {
    manifest: Value,
    files: Vec<String>,
    /// Host capabilities the package's source asks for, by static scan only.
    /// This is evidence, not a grant: nothing here is provided to the package.
    requires: Vec<String>,
}

/// Explicit update check: compares installed versions with npm `latest` (or the
/// community dist index when npm has no such package). This is a network action
/// and is never run in the background.
pub async fn updates(State(state): State<GatewayContext>) -> Result<Json<Value>, ApiError> {
    let installed = state
        .store
        .installed_packages()
        .map_err(ApiError::storage)?;
    let mut grouped: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    let mut active: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    for package in &installed {
        grouped
            .entry(package.package.clone())
            .or_default()
            .push(package.version.clone());
        if package.active {
            active.insert(package.package.clone(), package.version.clone());
        }
    }
    let client = http_client()?;
    let npm = registry_base(&state)?;
    let dist = dist_bases(&state).ok();
    // Checking 48 installed packages one after another made this endpoint take
    // minutes on a slow registry, which left the console showing a stale update
    // list while the user pressed "update all" again. The lookups are independent,
    // so run a bounded number at once; the dist index is fetched at most once.
    let dist_payload: tokio::sync::OnceCell<Option<Value>> = tokio::sync::OnceCell::new();
    let active = &active;
    let lookups = stream::iter(grouped.into_iter().map(|(package, mut versions)| {
        let client = &client;
        let npm = &npm;
        let dist = dist.as_ref();
        let dist_payload = &dist_payload;
        async move {
            versions.sort();
            versions.dedup();
            let (latest, source) = match npm_latest(client, npm, &package).await {
                Ok(version) => (Some(version), Some("npm")),
                Err(_) => {
                    let payload = dist_payload
                        .get_or_init(|| async {
                            match dist {
                                Some((base, fallback)) => {
                                    dist_index(client, base, fallback.as_ref()).await.ok()
                                }
                                None => None,
                            }
                        })
                        .await;
                    (
                        payload.as_ref().and_then(|index| latest_in_dist(index, &package)),
                        Some("dist"),
                    )
                }
            };
            // An update is newer than the version in use, not newer than every
            // version ever installed: keeping the old version for rollback must not
            // leave "update available" lit forever after an update.
            let current = active.get(&package).cloned().unwrap_or_else(|| {
                versions.iter().fold(String::new(), |best, version| {
                    if best.is_empty() || version_is_newer(version, &best) {
                        version.clone()
                    } else {
                        best
                    }
                })
            });
            let latest_version = latest.clone().filter(|latest| {
                validate_exact_version(latest).is_ok() && version_is_newer(latest, &current)
            });
            let update_available = latest_version.is_some();
            json!({
                "package": package,
                "current_version": current,
                "latest_version": latest_version,
                "latest_reported": latest,
                "source": source,
                "installed_versions": versions,
                "update_available": update_available,
                "error": if update_available { Value::Null } else { Value::String("PACKAGE_UPDATE_UNAVAILABLE".into()) },
            })
        }
    }))
    .buffer_unordered(8);
    let mut packages: Vec<Value> = lookups.collect().await;
    packages.sort_by(|left, right| {
        left["package"]
            .as_str()
            .unwrap_or_default()
            .cmp(right["package"].as_str().unwrap_or_default())
    });
    Ok(Json(json!({ "packages": packages })))
}

/// Latest installable version for one package, used only to prefill the
/// exact-version form. It is advisory: install still re-verifies the tarball it
/// downloads, and an operator may type an older version.
#[derive(Debug, Deserialize)]
pub struct LatestQuery {
    pub package: String,
}

pub async fn latest(
    State(state): State<GatewayContext>,
    Query(query): Query<LatestQuery>,
) -> Result<Json<Value>, ApiError> {
    let package = query.package.trim();
    if package.is_empty() || package.len() > 214 {
        return Err(ApiError::new(400, "INVALID_PACKAGE_NAME"));
    }
    let client = http_client()?;
    let npm = registry_base(&state)?;
    // A prefill is a convenience, not a blocking check: give npm a short budget so
    // a dist-only package does not leave the form spinning for the full 30s.
    let npm_probe = reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| PackageError::new(500, "PACKAGE_CLIENT_UNAVAILABLE").api())?;
    let (version, source) = match npm_latest(&npm_probe, &npm, package).await {
        Ok(version) => (version, "npm"),
        Err(_) => {
            let (dist, fallback) = dist_bases(&state)
                .ok()
                .ok_or_else(|| ApiError::new(404, "PACKAGE_UPDATE_UNAVAILABLE"))?;
            let index = dist_index(&client, &dist, fallback.as_ref()).await?;
            (
                latest_in_dist(&index, package)
                    .ok_or_else(|| ApiError::new(404, "PACKAGE_UPDATE_UNAVAILABLE"))?,
                "dist",
            )
        }
    };
    validate_exact_version(&version).map_err(|_| ApiError::new(502, "INVALID_UPSTREAM_VERSION"))?;
    Ok(Json(json!({
        "package": package,
        "version": version,
        "source": source,
    })))
}

async fn npm_latest(
    client: &reqwest::Client,
    base: &reqwest::Url,
    package: &str,
) -> Result<String, ApiError> {
    let encoded = package.replace('/', "%2F");
    let raw = format!("{}/{}/latest", base.as_str().trim_end_matches('/'), encoded);
    let url = reqwest::Url::parse(&raw)
        .map_err(|_| PackageError::new(500, "PACKAGE_REGISTRY_CONFIG_INVALID").api())?;
    if url.host_str() != base.host_str() || url.scheme() != base.scheme() {
        return Err(PackageError::new(500, "PACKAGE_REGISTRY_CONFIG_INVALID").api());
    }
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|_| PackageError::new(502, "PACKAGE_REGISTRY_UNREACHABLE").api())?;
    if !response.status().is_success() {
        return Err(PackageError::new(404, "PACKAGE_VERSION_NOT_FOUND").api());
    }
    let body = read_body_capped(response, MAX_METADATA_BYTES, "PACKAGE_METADATA_TOO_LARGE").await?;
    let value: Value = serde_json::from_slice(&body)
        .map_err(|_| PackageError::new(502, "PACKAGE_METADATA_INVALID").api())?;
    value
        .get("version")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| PackageError::new(502, "PACKAGE_METADATA_INVALID").api())
}

async fn dist_index(
    client: &reqwest::Client,
    base: &reqwest::Url,
    fallback: Option<&reqwest::Url>,
) -> Result<Value, ApiError> {
    let body = dist_index_body(client, base, fallback).await?;
    serde_json::from_slice(&body)
        .map_err(|_| PackageError::new(502, "PACKAGE_DIST_INDEX_INVALID").api())
}

/// The community dist index, downloaded whole even on a flaky network.
///
/// The index is several megabytes and some links (and corporate proxies) drop a
/// large body part-way. A dropped body used to surface as
/// `PACKAGE_DOWNLOAD_FAILED` on every update and install of a dist-only package;
/// the bytes already received are kept and the rest is asked for with a Range
/// request, so a truncation costs one retry rather than the whole download.
async fn dist_index_body(
    client: &reqwest::Client,
    base: &reqwest::Url,
    fallback: Option<&reqwest::Url>,
) -> Result<Vec<u8>, ApiError> {
    let primary = base
        .join("index.json")
        .map_err(|_| PackageError::new(500, "PACKAGE_DIST_CONFIG_INVALID").api())?;
    let mirror = fallback.and_then(|fallback| fallback.join("index.json").ok());
    let mut last = None;
    let mut missing = None;
    for url in std::iter::once(primary).chain(mirror) {
        match read_url_resumable(client, &url, MAX_DIST_INDEX_BYTES).await {
            Ok(body) => return Ok(body),
            // A 404 from one host is not the final answer while the other may
            // still carry the branch.
            Err(error) if error.body.error.code == "PACKAGE_VERSION_NOT_FOUND" => {
                missing = Some(error)
            }
            Err(error) => last = Some(error),
        }
    }
    Err(last
        .or(missing)
        .unwrap_or_else(|| PackageError::new(502, "PACKAGE_DIST_INDEX_FAILED").api()))
}

/// GET a URL and read its body to the end, resuming with Range after a drop.
async fn read_url_resumable(
    client: &reqwest::Client,
    url: &reqwest::Url,
    cap: usize,
) -> Result<Vec<u8>, ApiError> {
    let mut body: Vec<u8> = Vec::new();
    let mut expected: Option<u64> = None;
    for attempt in 0..8 {
        if attempt > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
        let mut request = client
            .get(url.clone())
            // Byte ranges are meaningless over a compressed representation.
            .header(reqwest::header::ACCEPT_ENCODING, "identity");
        if !body.is_empty() {
            request = request.header(reqwest::header::RANGE, format!("bytes={}-", body.len()));
        }
        let response = request.send().await.map_err(|_| {
            PackageError::new(502, "PACKAGE_DIST_INDEX_FAILED")
                .detail("the dist host could not be reached")
                .api()
        })?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(PackageError::new(404, "PACKAGE_VERSION_NOT_FOUND").api());
        }
        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE
            && expected == Some(body.len() as u64)
        {
            return Ok(body);
        }
        if !status.is_success() {
            return Err(PackageError::new(502, "PACKAGE_DIST_INDEX_FAILED")
                .detail(format!("dist index status {status}"))
                .api());
        }
        // A server that ignores Range answers 200 with the whole body again;
        // keeping the bytes we had would duplicate them.
        if status == reqwest::StatusCode::OK && !body.is_empty() {
            body.clear();
        }
        if expected.is_none() && status == reqwest::StatusCode::OK {
            expected = response.content_length();
        }
        let mut interrupted = false;
        let mut response = response;
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    if body.len() + chunk.len() > cap {
                        return Err(PackageError::new(413, "PACKAGE_DIST_INDEX_TOO_LARGE").api());
                    }
                    body.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Err(_) => {
                    interrupted = true;
                    break;
                }
            }
        }
        // A clean EOF before the advertised length is the same truncation as a
        // dropped chunk; the next attempt asks for the missing tail.
        if !interrupted && expected.is_none_or(|total| body.len() as u64 >= total) {
            return Ok(body);
        }
    }
    Err(PackageError::new(502, "PACKAGE_DOWNLOAD_FAILED")
        .detail("the download kept stopping early after 8 attempts")
        .api())
}

fn latest_in_dist(index: &Value, package: &str) -> Option<String> {
    index
        .get("packages")
        .and_then(|packages| packages.get(package))
        .and_then(|package| package.get("versions"))
        .and_then(Value::as_object)
        .and_then(|versions| {
            versions
                .keys()
                .max_by(|left, right| version_cmp(left, right))
        })
        .cloned()
}

fn version_cmp(left: &str, right: &str) -> std::cmp::Ordering {
    match (version_numbers(left), version_numbers(right)) {
        (Some(left), Some(right)) => {
            let length = left.len().max(right.len());
            for index in 0..length {
                let a = left.get(index).copied().unwrap_or(0);
                let b = right.get(index).copied().unwrap_or(0);
                match a.cmp(&b) {
                    std::cmp::Ordering::Equal => continue,
                    other => return other,
                }
            }
            std::cmp::Ordering::Equal
        }
        _ => left.cmp(right),
    }
}

fn version_is_newer(candidate: &str, current: &str) -> bool {
    version_cmp(candidate, current) == std::cmp::Ordering::Greater
}

fn version_numbers(version: &str) -> Option<Vec<u64>> {
    let core = version.split(['-', '+']).next()?;
    let parts: Vec<u64> = core
        .split('.')
        .map(|part| part.parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    if parts.is_empty() {
        return None;
    }
    Some(parts)
}

pub async fn list(State(state): State<GatewayContext>) -> Result<Json<Value>, ApiError> {
    let packages = state
        .store
        .installed_packages()
        .map_err(ApiError::storage)?;
    // In-memory, since this process started. A restart clears it on purpose:
    // persisted counters would let a restart hide a package that is failing.
    Ok(Json(json!({
        "packages": packages
            .iter()
            .map(|package| {
                let mut view = package_view(package);
                if let Some(stats) = crate::plugin_stats::activity(&state, &package.id)
                    .filter(|stats| !stats.is_idle())
                {
                    view["activity"] = json!({
                        "requests": stats.requests,
                        "request_failures": stats.request_failures,
                        "responses": stats.responses,
                        "signins": stats.signins,
                        "strategies": stats.strategies,
                        "strategy_failures": stats.strategy_failures,
                        "middleware": stats.middleware,
                        "middleware_failures": stats.middleware_failures,
                        "middleware_events": stats.middleware_events,
                        "middleware_event_failures": stats.middleware_event_failures,
                        "average_ms": stats.average_ms(),
                        "last_error": stats.last_error,
                        "last_at": stats.last_at,
                    });
                }
                view
            })
            .collect::<Vec<_>>(),
        // Whether this build can execute package hooks at all. Saying no while
        // provider/tools/middleware/search hooks do run made the console report a
        // working capability as missing.
        "runtime": {
            "supported": crate::provider_host::host_available(),
            "reason": if crate::provider_host::host_available() {
                Value::Null
            } else {
                json!("PROVIDER_HOST_UNAVAILABLE")
            },
        },
    })))
}

/// Install one explicitly chosen version of a package that the cached community
/// registry lists as a provider plugin.
///
/// The registry is the identity source: a package it does not list is not
/// installable here, so an arbitrary npm name cannot become a "known" plugin.
pub async fn install(
    State(state): State<GatewayContext>,
    Json(input): Json<InstallInput>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let package = input.package.trim();
    let version = input.version.trim();
    validate_package_name(package).map_err(PackageError::api)?;
    // A repository install is pinned by commit, not by a published version: an
    // empty version means "resolve the default branch now", and a non-empty one
    // is checked against the commit after it is resolved.
    let from_repository = input
        .spec
        .as_deref()
        .map(str::trim)
        .is_some_and(|spec| !spec.is_empty());
    if !from_repository {
        validate_exact_version(version).map_err(PackageError::api)?;
    }

    let cache = state.store.market_cache().map_err(ApiError::storage)?;
    let (listed, providers) = match cache.as_ref() {
        Some(cache) => match registry_providers(&cache.payload, package) {
            Ok(providers) => (true, providers),
            Err(error) if error.body.error.code == "PACKAGE_NOT_IN_MARKET" => (false, Vec::new()),
            Err(error) => return Err(error),
        },
        None => (false, Vec::new()),
    };
    if !listed && !input.allow_unlisted {
        return Err(if cache.is_none() {
            PackageError::new(409, "MARKET_NOT_LOADED").api()
        } else {
            PackageError::new(404, "PACKAGE_NOT_IN_MARKET").api()
        });
    }
    // magpie installs every plugin kind (provider/tools/page/middleware/agent/
    // search). A non-provider package carries a `kind` and no providers; it is
    // installed and its hooks run in the isolated host, not routed as a model.
    let kind = if listed {
        let cache = cache.as_ref().expect("listed implies cache");
        let declared = registry_entry_kind(&cache.payload, package);
        let kind = if !providers.is_empty() {
            "provider".to_owned()
        } else if let Some(k) = declared {
            validated_kind(&k).ok_or_else(|| {
                PackageError::new(422, "PLUGIN_TYPE_UNSUPPORTED")
                    .detail("the registry entry names an unknown plugin kind")
                    .api()
            })?
        } else {
            return Err(PackageError::new(422, "PLUGIN_TYPE_UNSUPPORTED")
                .detail("the registry entry names neither providers nor a plugin kind")
                .api());
        };
        // A withdrawn package is refused for new installs (magpie RefuseWithdrawn):
        // the registry author says it must not be taken up by anyone new.
        if registry_entry_flag(&cache.payload, package, "withdrawn") {
            return Err(PackageError::new(422, "PACKAGE_WITHDRAWN")
                .detail("the registry lists this package as withdrawn; it cannot be installed")
                .api());
        }
        kind
    } else {
        // Classified from the artifact after download; empty until then.
        String::new()
    };

    if state
        .store
        .installed_package_by_version(package, version)
        .map_err(ApiError::storage)?
        .is_some()
    {
        return Err(PackageError::new(409, "PACKAGE_ALREADY_INSTALLED").api());
    }

    let client = http_client()?;
    // A repository spec bypasses npm and dist entirely: 511 of the 686 tagged
    // packages are published nowhere else. The commit sha becomes the version,
    // so "installed from main" is a fixed artefact rather than a moving target.
    let mut spec_label: Option<String> = None;
    let mut commit: Option<String> = None;
    let mut version = version.to_owned();
    // Set only by the npm/dist path: a repository tarball publishes no metadata.
    let mut metadata_integrity: Option<String> = None;
    let mut metadata_has_install_scripts = false;
    let tarball = if let Some(spec) = input
        .spec
        .as_deref()
        .map(str::trim)
        .filter(|spec| !spec.is_empty())
    {
        let parsed = crate::github::GithubSpec::parse(spec)?;
        let github = crate::github::client()?;
        let artefact = crate::github::fetch(&github, &parsed, MAX_REPO_ARCHIVE_BYTES).await?;
        // A caller that names a version must be naming this commit, or it is
        // asking for something the repository does not have.
        if !version.is_empty() && !artefact.sha.starts_with(&version) {
            return Err(PackageError::new(409, "PACKAGE_VERSION_MISMATCH")
                .detail(format!(
                    "{} is at {}, not {version}",
                    parsed.label(),
                    &artefact.sha[..12.min(artefact.sha.len())]
                ))
                .api());
        }
        version = artefact.sha[..12.min(artefact.sha.len())].to_owned();
        spec_label = Some(parsed.label());
        commit = Some(artefact.sha.clone());
        artefact.bytes
    } else {
        let npm_base = registry_base(&state)?;
        let metadata_url = version_url(&npm_base, package, &version)?;
        // npm is asked first. A 404 means "this exact version is not on npm",
        // which is the normal case for a community package published only to the
        // dist branch; any other npm failure is not silently papered over.
        let (base, metadata, dist_fallback) =
            match fetch_metadata(&client, &metadata_url, &npm_base, package, &version).await {
                Ok(metadata) => (npm_base, metadata, None),
                Err(error) if error.body.error.code == "PACKAGE_VERSION_NOT_FOUND" => {
                    let (dist, fallback) = dist_bases(&state)?;
                    let metadata =
                        fetch_dist_metadata(&client, &dist, package, &version, fallback.as_ref())
                            .await?;
                    (dist, metadata, fallback)
                }
                Err(error) => return Err(error),
            };
        // A tarball gets its own client: a CDN redirect is normal, and refusing
        // it broke every install behind the mirror switch.
        let tarball_client = tarball_client(&base)?;
        metadata_integrity = Some(metadata.integrity.clone());
        metadata_has_install_scripts = metadata.has_install_scripts;
        download_tarball(&tarball_client, &base, &metadata, dist_fallback.as_ref()).await?
    };
    let inspected = inspect_tarball(&tarball, package, &version, !from_repository)?;
    // pi's packages register providers with pi's own loader, which needs pi's
    // runtime (and Bun). This gateway ships neither, so a pi package would
    // install and then never run. Saying so is better than a silent no-op.
    if pi_package(&inspected.manifest) {
        return Err(PackageError::new(422, "PI_PACKAGE_UNSUPPORTED")
            .detail(
                "this is a pi package; it needs the pi runtime, which this gateway does not ship",
            )
            .api());
    }
    let (kind, provider_ids, unreviewed) = if listed {
        (kind, providers, false)
    } else {
        // An explicitly allowed unlisted package has no registry metadata. Its
        // own `magpie.kind` is authoritative; otherwise the isolated enumerator
        // reports which hooks the factories actually expose. Guessing from the
        // name is not allowed.
        let mut resolved = manifest_plugin_kind(&inspected.manifest);
        let mut provider_ids = manifest_provider_ids(&inspected.manifest);
        // Enumerate whenever the kind is undeclared **or** no provider id is
        // known yet. The second case is not limited to `kind == "provider"`: a
        // package can declare a middleware hook and still export a provider
        // (`magpie-turn-guard` declares `magpie.middleware` and serves one), and
        // skipping enumeration there left `provider_ids` empty on a package that
        // does have a provider.
        if resolved.is_none() || provider_ids.is_empty() {
            let bytes = tarball.clone();
            let runtime =
                tokio::task::spawn_blocking(move || crate::provider_host::inspect_package(&bytes))
                    .await
                    .ok()
                    .flatten();
            if let Some((kinds, runtime_ids)) = runtime {
                if resolved.is_none() {
                    resolved = primary_kind(&kinds).map(str::to_owned);
                }
                if provider_ids.is_empty() {
                    provider_ids = runtime_ids;
                }
            }
        }
        // The factories exposed nothing; fall back to what the manifest named.
        // A package with a module and an accessory page still installs as the
        // accessory if the module turns out to serve no provider.
        if resolved.is_none() {
            resolved = manifest_declared_kind(&inspected.manifest);
        }
        let kind = resolved.ok_or_else(|| {
            PackageError::new(422, "PLUGIN_TYPE_UNSUPPORTED")
                .detail("the unlisted package declares no recognised plugin kind or hook")
                .api()
        })?;
        (kind, provider_ids, true)
    };

    let manifest_json = json!({
        "name": inspected.manifest["name"],
        "version": inspected.manifest["version"],
        "kind": kind,
        "provider_ids": provider_ids,
        "unreviewed": unreviewed,
        "has_install_scripts": metadata_has_install_scripts
            || manifest_declares_install_script(&inspected.manifest),
        "os": inspected.manifest.get("os").cloned().unwrap_or(Value::Null),
        "cpu": inspected.manifest.get("cpu").cloned().unwrap_or(Value::Null),
        "description": inspected.manifest.get("description").cloned().unwrap_or(Value::Null),
        "license": inspected.manifest.get("license").cloned().unwrap_or(Value::Null),
        "requires": inspected.requires,
        // Whether the package also ships a page. A provider can carry one as an
        // accessory (`magpie-workbuddy-plus` declares both `main` and `page`),
        // so the console must not decide by kind alone whether to offer it.
        "page": inspected
            .manifest
            .get("magpie")
            .and_then(|magpie| magpie.get("page"))
            .filter(|page| page.get("file").and_then(Value::as_str).is_some())
            .map(|page| {
                json!({
                    "file": page.get("file").cloned().unwrap_or(Value::Null),
                    "title": page.get("title").cloned().unwrap_or(Value::Null),
                })
            })
            .unwrap_or(Value::Null),
        // Whether the package also ships an agent module. The console offers the
        // "configure a local app" flow from this flag, so it must not be inferred
        // from the kind alone (a provider can carry an agent file beside it).
        "agent": inspected
            .manifest
            .get("magpie")
            .and_then(|magpie| magpie.get("agent"))
            .is_some()
            || inspected
                .files
                .iter()
                .any(|path| path.ends_with(".agent.js") || path.ends_with(".agent.mjs")),
        // Whether the package ships a request-hooks module (`magpie.hooks` or a
        // `*.hooks.*` file). Such a package runs on the request path, before
        // middleware.
        "hooks": inspected
            .manifest
            .get("magpie")
            .and_then(|magpie| magpie.get("hooks"))
            .is_some()
            || inspected.files.iter().any(|path| {
                [".hooks.js", ".hooks.mjs", ".hooks.ts", ".hooks.mts"]
                    .iter()
                    .any(|suffix| path.ends_with(suffix))
            }),
        // Whether the package suggests options (`magpie.options`). The console
        // offers its options editor from this flag.
        "has_options": inspected
            .manifest
            .get("magpie")
            .and_then(|magpie| magpie.get("options"))
            .is_some_and(serde_json::Value::is_object),
        // Whether the package also ships a routing module (`magpie.gateway`).
        // A group may then name one of its strategies.
        "gateway": inspected
            .manifest
            .get("magpie")
            .and_then(|magpie| magpie.get("gateway"))
            .is_some()
            || inspected
                .files
                .iter()
                .any(|path| path.ends_with(".gateway.js") || path.ends_with(".gateway.mjs")),
        // A repository install is pinned to a commit, not a published version.
        // Recording both is what lets a rollback and an update check mean
        // something: the spec says where it came from, the commit says what it
        // was, and neither is inferred later.
        "spec": spec_label,
        "commit": commit,
    });
    let files = Value::Array(
        inspected
            .files
            .iter()
            .map(|path| Value::String(path.clone()))
            .collect(),
    );
    // An npm/dist tarball is bound to the integrity value its registry published.
    // A repository tarball has no published value, so the digest of the bytes we
    // received is the binding: it is what a later rollback verifies against.
    let integrity = metadata_integrity.unwrap_or_else(|| {
        format!(
            "sha512-{}",
            base64::engine::general_purpose::STANDARD.encode(Sha512::digest(&tarball))
        )
    });
    let record = InstalledPackage {
        id: new_id("pkg_"),
        package: package.to_owned(),
        version: version.clone(),
        integrity,
        sha256: hex_sha256(&tarball),
        size_bytes: tarball.len() as u64,
        installed_at: now_ms(),
        active: false,
        disabled_at: None,
        manifest: manifest_json.to_string(),
        files: files.to_string(),
    };
    state
        .store
        .insert_installed_package(&record, &tarball)
        .map_err(|_| PackageError::new(409, "PACKAGE_ALREADY_INSTALLED").api())?;
    Ok((StatusCode::CREATED, Json(package_view(&record))))
}

pub async fn enable(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let record = state
        .store
        .installed_package(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| PackageError::new(404, "PACKAGE_NOT_FOUND").api())?;
    // Enabling is where a package becomes runnable, so it is where its files and
    // dependencies are put on disk. A package with no dependencies and no build
    // step still gets unpacked: one directory it keeps beats a temp directory
    // re-extracted on every request.
    let install = if record.active {
        // Do not replace the files of a version that is already serving traffic.
        None
    } else {
        Some(prepare_package(&state, &record).await?)
    };
    let migrated = switch_package(&state, &record, None)?;
    // A provider package's factory now runs in a sidecar so its own timers (a
    // vendor load report) live between requests. Enabling a new version stops the
    // previous one's sidecar.
    crate::provider_timer::stop_other_versions(&state, &record.package, &id);
    let _ = crate::provider_timer::ensure(&state, &id);
    let updated = state
        .store
        .installed_package(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| PackageError::new(404, "PACKAGE_NOT_FOUND").api())?;
    let mut view = package_view(&updated);
    if let Some(object) = view.as_object_mut() {
        if let Some(install) = install {
            object.insert("dependencies".into(), json!(install));
        }
        object.insert("migrated_connections".into(), json!(migrated));
        // A package whose declared entry is a build output has nothing runnable
        // in its tarball. Saying so is better than failing to load it later with
        // a module-not-found the operator cannot act on.
        let files: Vec<String> =
            serde_json::from_str::<Vec<String>>(&updated.files).unwrap_or_default();
        let manifest: Value = serde_json::from_str(&updated.manifest).unwrap_or(Value::Null);
        let raw = state
            .data_dir
            .as_deref()
            .map(|dir| crate::materialize::package_dir(dir, &updated.id).join("package.json"))
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .unwrap_or(manifest);
        object.insert(
            "needs_build".into(),
            json!(crate::materialize::needs_build(&raw, &files)),
        );
        // Enumerate once more from the materialised directory: this is the first
        // moment a package's runtime dependencies are actually present, so it is
        // the first moment its provider ids can be read truthfully.
        if let Some(dir) = state
            .data_dir
            .as_deref()
            .map(|root| crate::materialize::package_dir(root, &updated.id))
            .filter(|dir| dir.join("package.json").is_file())
        {
            let resolved = tokio::task::spawn_blocking(move || {
                crate::provider_host::inspect_package_dir(&dir)
            })
            .await
            .ok()
            .flatten();
            if let Some((kinds, ids)) = resolved {
                object.insert("kinds".into(), json!(kinds));
                object.insert("provider_ids".into(), json!(ids));
            }
        }
    }
    Ok(Json(view))
}

/// Verify the stored artefact and prepare its dependencies before changing the
/// active version. Keep npm's raw output out of the management error body.
async fn prepare_package(
    state: &GatewayContext,
    record: &InstalledPackage,
) -> Result<crate::materialize::DependencyInstall, ApiError> {
    let Some(data_dir) = state.data_dir.as_deref() else {
        // No writable home: keep the per-request extraction behaviour.
        return Ok(crate::materialize::DependencyInstall {
            needed: false,
            ok: true,
            error: None,
        });
    };
    let Some(tarball) = state
        .store
        .installed_package_tarball(&record.id)
        .map_err(ApiError::storage)?
    else {
        return Err(PackageError::new(404, "PACKAGE_NOT_FOUND").api());
    };
    if hex_sha256(&tarball) != record.sha256 {
        return Err(ApiError::new(422, "PACKAGE_INTEGRITY_MISMATCH"));
    }
    let target = crate::materialize::package_dir(data_dir, &record.id);
    let dir = target.clone();
    tokio::task::spawn_blocking(move || crate::materialize::unpack(&tarball, &dir))
        .await
        .map_err(|_| {
            PackageError::new(500, "PACKAGE_UNPACK_FAILED")
                .detail("the unpacking task failed")
                .api()
        })??;
    // The stored manifest is our own allowlisted summary; whether the package
    // declares dependencies has to come from the package's own package.json.
    let declared = std::fs::read_to_string(target.join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .is_some_and(|manifest| crate::materialize::declares_dependencies(&manifest));
    let install = crate::materialize::install_dependencies(&target, declared).await;
    if !install.ok {
        return Err(ApiError::new(422, "PACKAGE_DEPENDENCIES_NOT_READY"));
    }
    Ok(install)
}

/// A version can remain pinned by a connection after another version becomes
/// the default. An explicit disable, unlike losing the default slot, revokes it.
pub(crate) fn execution_package(
    state: &GatewayContext,
    name: &str,
    version: &str,
) -> Result<InstalledPackage, ApiError> {
    let package = state
        .store
        .installed_package_by_version(name, version)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(422, "PACKAGE_NOT_INSTALLED"))?;
    if package.disabled_at.is_some() {
        return Err(ApiError::new(409, "PACKAGE_DISABLED"));
    }
    Ok(package)
}

pub(crate) fn connection_package(
    state: &GatewayContext,
    connection: &gateway_domain::ProviderConnection,
) -> Result<InstalledPackage, ApiError> {
    execution_package(
        state,
        connection.package_name.as_deref().unwrap_or_default(),
        connection.package_version.as_deref().unwrap_or_default(),
    )
}

pub async fn disable(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let record = state
        .store
        .installed_package(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| PackageError::new(404, "PACKAGE_NOT_FOUND").api())?;
    if record.disabled_at.is_none() {
        state
            .store
            .disable_installed_package(&id, now_ms())
            .map_err(ApiError::storage)?;
        // Its timers stop with it; a disabled package must not keep reporting.
        crate::provider_timer::stop(&state, &id);
        crate::strategies::stop(&state, &id);
    }
    let updated = state
        .store
        .installed_package(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| PackageError::new(404, "PACKAGE_NOT_FOUND").api())?;
    Ok(Json(package_view(&updated)))
}

/// Remove one installed version at the operator's explicit request. Connections
/// pinned to it are reported, not silently deleted: the operator decides.
pub async fn remove(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let record = state
        .store
        .installed_package(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| PackageError::new(404, "PACKAGE_NOT_FOUND").api())?;
    let pinned = state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?
        .into_iter()
        .any(|connection| {
            connection.package_name.as_deref() == Some(record.package.as_str())
                && connection.package_version.as_deref() == Some(record.version.as_str())
        });
    if pinned {
        return Err(PackageError::new(409, "PACKAGE_IN_USE").api());
    }
    state
        .store
        .delete_installed_package(&id)
        .map_err(ApiError::storage)?;
    crate::provider_timer::stop(&state, &id);
    Ok(StatusCode::NO_CONTENT)
}

/// The `magpie.options` a package declares in its own `package.json`.
pub(crate) fn declared_options(state: &GatewayContext, package_id: &str) -> Option<Value> {
    let record = state.store.installed_package(package_id).ok().flatten()?;
    let dir = state
        .data_dir
        .as_deref()
        .map(|root| crate::materialize::package_dir(root, &record.id))?;
    let raw = std::fs::read_to_string(dir.join("package.json")).ok()?;
    let manifest: Value = serde_json::from_str(&raw).ok()?;
    manifest
        .get("magpie")
        .and_then(|magpie| magpie.get("options"))
        .filter(|options| options.is_object())
        .cloned()
}

/// What a package's middleware, strategies and hooks run with: the operator's
/// override, else the package's declared defaults, else `{}`.
///
/// A stored empty object is an override that clears the defaults; "not stored"
/// and "stored empty" are deliberately different states.
pub(crate) fn effective_options(state: &GatewayContext, package_id: &str) -> Value {
    if let Ok(Some(stored)) = state.store.package_options(package_id) {
        return stored;
    }
    declared_options(state, package_id).unwrap_or_else(|| json!({}))
}

fn options_view(state: &GatewayContext, package_id: &str) -> Value {
    let defaults = declared_options(state, package_id);
    let stored = state.store.package_options(package_id).ok().flatten();
    json!({
        "defaults": defaults,
        "options": stored,
        "effective": effective_options(state, package_id),
    })
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionsInput {
    /// `null` removes the override and goes back to the package's defaults.
    pub options: Value,
}

pub async fn options(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let record = state
        .store
        .installed_package(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| PackageError::new(404, "PACKAGE_NOT_FOUND").api())?;
    Ok(Json(options_view(&state, &record.id)))
}

pub async fn save_options(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
    Json(input): Json<OptionsInput>,
) -> Result<Json<Value>, ApiError> {
    let record = state
        .store
        .installed_package(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| PackageError::new(404, "PACKAGE_NOT_FOUND").api())?;
    if input.options.is_null() {
        state
            .store
            .clear_package_options(&record.id)
            .map_err(ApiError::storage)?;
        return Ok(Json(options_view(&state, &record.id)));
    }
    if !input.options.is_object() {
        return Err(PackageError::new(422, "OPTIONS_NOT_OBJECT")
            .detail("options is a JSON object; use null to clear the override")
            .api());
    }
    if input.options.to_string().len() > 16 * 1024 {
        return Err(PackageError::new(422, "OPTIONS_TOO_LARGE")
            .detail("options must serialize to at most 16 KiB")
            .api());
    }
    state
        .store
        .save_package_options(&record.id, &input.options, now_ms())
        .map_err(ApiError::storage)?;
    Ok(Json(options_view(&state, &record.id)))
}

/// One installed package's facts plus its README, read from the stored tarball.
/// Read-only: nothing is executed; the README is shown as plain text.
pub async fn detail(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let record = state
        .store
        .installed_package(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| PackageError::new(404, "PACKAGE_NOT_FOUND").api())?;
    let tarball = state
        .store
        .installed_package_tarball(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| PackageError::new(404, "PACKAGE_NOT_FOUND").api())?;
    // Prefer runtime enumeration (magpie host `init` equivalent): run every
    // exported factory in the sandboxed Node sidecar and read the live
    // provider×method list. This is what makes ALL login buttons appear,
    // including providers the registry never listed. Fall back to the static
    // text scan when Node is unavailable, and say which source was used.
    let runtime = tokio::task::spawn_blocking({
        let tarball = tarball.clone();
        move || crate::provider_host::enumerate_methods(&tarball)
    })
    .await
    .ok()
    .flatten()
    // An empty enumeration (a package with no callable factories) carries no
    // information; fall back to the static scan rather than showing nothing.
    .filter(|providers| providers.as_array().is_some_and(|list| !list.is_empty()));
    let extracted = tokio::task::spawn_blocking(move || read_readme_and_methods(&tarball))
        .await
        .map_err(|_| ApiError::new(500, "PACKAGE_READ_FAILED"))?;
    let mut view = package_view(&record);
    if let Some(object) = view.as_object_mut() {
        object.insert("readme".into(), Value::String(extracted.readme));
        object.insert("needs_node".into(), Value::Bool(extracted.needs_node));
        match runtime {
            Some(providers) => {
                object.insert("providers_runtime".into(), providers.clone());
                object.insert("methods_source".into(), json!("runtime"));
                // Flat list for the simple detail view: every method of every provider.
                let flat: Vec<Value> = providers
                    .as_array()
                    .map(|list| {
                        list.iter()
                            .flat_map(|p| {
                                let pid = p.get("id").and_then(Value::as_str).unwrap_or("");
                                p.get("methods")
                                    .and_then(Value::as_array)
                                    .map(|ms| {
                                        ms.iter()
                                            .map(|m| {
                                                let mut m = m.clone();
                                                if let Some(o) = m.as_object_mut() {
                                                    o.insert("provider_id".into(), json!(pid));
                                                }
                                                m
                                            })
                                            .collect::<Vec<_>>()
                                    })
                                    .unwrap_or_default()
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                object.insert("auth_methods".into(), json!(flat));
            }
            None => {
                object.insert("auth_methods".into(), json!(extracted.methods));
                object.insert("methods_source".into(), json!("static"));
            }
        }
    }
    Ok(Json(view))
}

struct Extracted {
    readme: String,
    methods: Vec<Value>,
    needs_node: bool,
}

/// Read the README and statically extract the package's declared sign-in methods
/// from `package/index.mjs`. Nothing is executed: this is a text scan of the
/// `auth.methods` array, so a Node-only package still shows what it offers.
fn read_readme_and_methods(bytes: &[u8]) -> Extracted {
    const CAP: u64 = 256 * 1024;
    let decoder = flate2::read::GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(decoder);
    let mut readme = String::new();
    let mut contents: std::collections::HashMap<String, Vec<u8>> = std::collections::HashMap::new();
    if let Ok(entries) = archive.entries() {
        for entry in entries.flatten() {
            let Ok(path) = entry.path() else { continue };
            let text = path.to_string_lossy().into_owned();
            let Some(rel) = text.strip_prefix("package/") else {
                continue;
            };
            let rel = rel.to_owned();
            let mut buf = Vec::new();
            if entry.take(CAP).read_to_end(&mut buf).is_err() {
                continue;
            }
            if rel == "README.md" || rel == "readme.md" {
                readme = String::from_utf8_lossy(&buf).into_owned();
            }
            contents.insert(rel, buf);
        }
    }
    // Every JavaScript module, not only the first declared entry. A package's
    // `exports["."]` is often its OpenCode 2.x helper while the sign-in methods
    // live in `index.mjs`/`main`; reading one file showed "no login methods" for
    // packages that plainly have them (Doubao Work). Test fixtures are skipped:
    // their fake methods are not the package's.
    let mut methods = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut needs_node = false;
    for (rel, buf) in &contents {
        if !(rel.ends_with(".mjs") || rel.ends_with(".js") || rel.ends_with(".cjs")) {
            continue;
        }
        let lower = rel.to_ascii_lowercase();
        if lower.starts_with("node_modules/")
            || lower.contains("/test")
            || lower.starts_with("test")
            || lower.contains("__tests__")
        {
            continue;
        }
        let text = String::from_utf8_lossy(buf);
        if !needs_node && text.contains("node:") {
            needs_node = true;
        }
        for method in extract_auth_methods(&text) {
            let key = format!(
                "{}|{}",
                method.get("type").and_then(Value::as_str).unwrap_or(""),
                method.get("label").and_then(Value::as_str).unwrap_or("")
            );
            if seen.insert(key) {
                methods.push(method);
            }
            if methods.len() >= 16 {
                break;
            }
        }
        if methods.len() >= 16 {
            break;
        }
    }
    Extracted {
        readme,
        methods,
        needs_node,
    }
}

/// Static scan of `auth.methods` entries: `{ type: "oauth"|"api", label: "…" }`.
/// Returns label/type pairs in declaration order. A package whose methods are
/// built dynamically may yield fewer; that is honest, not a guess.
fn extract_auth_methods(source: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut rest = source;
    while let Some(pos) = rest.find("type:") {
        let after = &rest[pos + 5..];
        let ty = after
            .trim_start()
            .strip_prefix('"')
            .and_then(|s| s.split('"').next())
            .unwrap_or("");
        if ty == "oauth" || ty == "api" {
            // Look ahead a bounded window for the matching label. The bound is a
            // byte budget, so it must be moved back to a UTF-8 character
            // boundary: a package whose source has Chinese comments at byte 400
            // used to panic here, and the detail endpoint then reported
            // PACKAGE_READ_FAILED — the console showed "no login method" for a
            // package that plainly has one.
            let mut end = after.len().min(400);
            while end > 0 && !after.is_char_boundary(end) {
                end -= 1;
            }
            let window = &after[..end];
            if let Some(lp) = window.find("label:") {
                let la = &window[lp + 6..];
                let label = la
                    .trim_start()
                    .strip_prefix('"')
                    .and_then(|s| s.split('"').next())
                    .unwrap_or("");
                if !label.is_empty() {
                    out.push(json!({ "type": ty, "label": label }));
                }
            }
        }
        rest = &rest[pos + 5..];
        if out.len() >= 16 {
            break;
        }
    }
    out
}

#[cfg(test)]
mod method_scan_tests {
    use super::extract_auth_methods;

    /// The 400-byte lookahead used to be sliced blindly; a Chinese character
    /// straddling that offset panicked the blocking task, the detail endpoint
    /// answered PACKAGE_READ_FAILED, and the console told the operator the
    /// package declares no sign-in method.
    #[test]
    fn a_multibyte_character_at_the_lookahead_boundary_does_not_panic() {
        let prefix = "\"oauth\", label: \"短信登录\", note: \"";
        let pad = 399usize.saturating_sub(1 + prefix.len());
        let source = format!("type: {}{}\u{4f60}", prefix, "a".repeat(pad));
        let methods = extract_auth_methods(&source);
        assert_eq!(methods.len(), 1, "{methods:?}");
        assert_eq!(methods[0]["label"], "短信登录");
    }
}

/// Activate a previously installed version. The target is named or is the
/// newest other installed version; this function never picks a different
/// package to "keep working".
pub async fn rollback(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
    Json(input): Json<RollbackInput>,
) -> Result<Json<Value>, ApiError> {
    let record = state
        .store
        .installed_package(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| PackageError::new(404, "PACKAGE_NOT_FOUND").api())?;
    let all = state
        .store
        .installed_packages()
        .map_err(ApiError::storage)?;
    let siblings: Vec<&InstalledPackage> = all
        .iter()
        .filter(|entry| entry.package == record.package)
        .collect();
    let target = match input.version.as_deref() {
        Some(version) => siblings
            .iter()
            .find(|entry| entry.version == version)
            .copied(),
        None => siblings
            .iter()
            .find(|entry| entry.version != record.version)
            .copied(),
    }
    .ok_or_else(|| PackageError::new(404, "PACKAGE_ROLLBACK_TARGET_NOT_FOUND").api())?;
    if target.version == record.version {
        return Err(PackageError::new(409, "PACKAGE_ROLLBACK_TARGET_CURRENT").api());
    }
    // Rollback precheck (O1): a rollback activates an already installed
    // version, so the target must still be a usable artefact and must not have
    // been explicitly disabled by the operator. Refusing before the switch
    // leaves the current active version and every follower untouched.
    if target.disabled_at.is_some() {
        return Err(PackageError::new(409, "PACKAGE_DISABLED").api());
    }
    let tarball = state
        .store
        .installed_package_tarball(&target.id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(422, "PACKAGE_INTEGRITY_MISMATCH"))?;
    if hex_sha256(&tarball) != target.sha256 {
        return Err(ApiError::new(422, "PACKAGE_INTEGRITY_MISMATCH"));
    }
    let migrated = switch_package(&state, target, Some(&record.id))?;
    // Notify the host only after the slot and followers have committed.
    crate::provider_timer::stop_other_versions(&state, &record.package, &target.id);
    let _ = crate::provider_timer::ensure(&state, &target.id);
    let updated = state
        .store
        .installed_package(&target.id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| PackageError::new(404, "PACKAGE_NOT_FOUND").api())?;
    let mut view = package_view(&updated);
    if let Some(object) = view.as_object_mut() {
        object.insert("migrated_connections".into(), json!(migrated));
    }
    Ok(Json(view))
}

fn package_view(record: &InstalledPackage) -> Value {
    json!({
        "id": record.id,
        "package": record.package,
        "version": record.version,
        "integrity": record.integrity,
        "sha256": record.sha256,
        "size_bytes": record.size_bytes,
        "installed_at": record.installed_at,
        "active": record.active,
        "disabled_at": record.disabled_at,
        "status": if record.active {
            "enabled"
        } else if record.disabled_at.is_some() {
            "disabled"
        } else {
            "installed"
        },
        // Derived, not stored: the plan pins a package connection to name,
        // version, digest AND execution fingerprint. The fingerprint is a
        // deterministic function of those three, so a connection can verify it
        // without a new column, and the console can fill it instead of asking.
        "execution_fingerprint": execution_fingerprint_for(&record.package, &record.version, &record.sha256),
        "manifest": serde_json::from_str::<Value>(&record.manifest).unwrap_or(Value::Null),
        "files": serde_json::from_str::<Value>(&record.files).unwrap_or_else(|_| json!([])),
        // Hooks for this package run in the isolated host, so "runnable" is a
        // fact about the host binary, not a policy decision. A package whose
        // capability is outside this relay's scope says so separately.
        "runnable": crate::provider_host::host_available(),
        "blocked_reason": if crate::provider_host::host_available() {
            Value::Null
        } else {
            json!("PROVIDER_HOST_UNAVAILABLE")
        },
    })
}

/// Whether a package is a **pi** package.
///
/// The reference project runs pi packages through pi's own loader and Bun. This
/// gateway ships neither, so such a package would install and then never serve
/// anything. The markers are pi's own: a `pi` manifest, the `pi-package`
/// keyword, or a dependency on pi's agent package.
fn pi_package(manifest: &Value) -> bool {
    if manifest.get("pi").is_some_and(Value::is_object) {
        return true;
    }
    if manifest
        .get("keywords")
        .and_then(Value::as_array)
        .is_some_and(|keywords| {
            keywords
                .iter()
                .any(|keyword| keyword.as_str() == Some("pi-package"))
        })
    {
        return true;
    }
    ["dependencies", "peerDependencies"].iter().any(|field| {
        manifest
            .get(*field)
            .and_then(Value::as_object)
            .is_some_and(|deps| {
                deps.keys().any(|name| {
                    name == "@earendil-works/pi-coding-agent"
                        || name == "@mariozechner/pi-coding-agent"
                })
            })
    })
}

/// The registry entry's plugin kind (tools/page/middleware/agent/search), if any.
fn registry_entry_kind(payload: &str, package: &str) -> Option<String> {
    let registry: Value = serde_json::from_str(payload).ok()?;
    registry
        .get("plugins")?
        .as_array()?
        .iter()
        .find(|entry| entry.get("package").and_then(Value::as_str) == Some(package))?
        .get("kind")?
        .as_str()
        .map(str::to_owned)
}

/// Plugin kinds this build knows how to install. An unlisted package must name
/// one of these (or expose the matching hook); a typo is a refusal, not a new
/// category.
fn validated_kind(kind: &str) -> Option<String> {
    matches!(
        kind,
        "provider" | "middleware" | "tools" | "page" | "agent" | "search" | "routing"
    )
    .then(|| kind.to_owned())
}

/// What the package says about itself in `package.json`'s `magpie` object.
fn manifest_plugin_kind(manifest: &Value) -> Option<String> {
    let magpie = manifest.get("magpie")?;
    if let Some(kind) = magpie.get("kind").and_then(Value::as_str) {
        if let Some(kind) = validated_kind(kind) {
            return Some(kind);
        }
    }
    if magpie
        .get("providers")
        .and_then(Value::as_array)
        .is_some_and(|providers| !providers.is_empty())
    {
        return Some("provider".to_owned());
    }
    // magpie declares a plugin's kind by naming its hook (`magpie.agent`,
    // `magpie.middleware`, …), not by a `kind` field. Reading only `kind` and
    // `providers` classified ten of fourteen sampled GitHub plugins as "no
    // recognised kind", which is why they could not be installed at all.
    //
    // `agent` is checked before `provider`: a package that ships an agent file
    // beside a module is still an agent (provider-plugins.md, "whether or not it
    // has a main or exports").
    for (key, kind) in [
        ("agent", "agent"),
        ("search", "search"),
        ("routing", "routing"),
        // A hooks-only package is listed as middleware: it runs on the request
        // path, which is what the middleware shelf means here.
        ("hooks", "middleware"),
    ] {
        if magpie.get(key).is_some_and(is_declared_hook) {
            return Some(kind.to_owned());
        }
    }
    // A page, a middleware or tools beside a module is that module's accessory,
    // not the package's kind (`magpie-workbuddy-plus` declares both a provider
    // module and a page). Leave the kind to the enumerator, which sees what the
    // factories actually expose; `manifest_declared_kind` is the fallback.
    if has_module(manifest) {
        return None;
    }
    manifest_declared_kind(manifest)
}

/// The kind a `magpie.<hook>` names, whether or not a module also exists.
fn manifest_declared_kind(manifest: &Value) -> Option<String> {
    let magpie = manifest.get("magpie")?;
    for (key, kind) in [
        ("agent", "agent"),
        ("middleware", "middleware"),
        ("search", "search"),
        ("routing", "routing"),
        ("tools", "tools"),
        ("page", "page"),
    ] {
        if magpie.get(key).is_some_and(is_declared_hook) {
            return Some(kind.to_owned());
        }
    }
    None
}

/// Whether the package ships a module of its own (`main` or `exports`).
fn has_module(manifest: &Value) -> bool {
    manifest
        .get("main")
        .and_then(Value::as_str)
        .is_some_and(|main| !main.trim().is_empty())
        || manifest
            .get("exports")
            .is_some_and(|exports| match exports {
                Value::String(path) => !path.trim().is_empty(),
                Value::Object(map) => !map.is_empty(),
                _ => false,
            })
}

/// Whether a `magpie.<hook>` value actually declares the hook.
///
/// A string is the file to load; an object carries its settings (`page.title`,
/// `agent` and so on). `false`/`null` explicitly disables it, and anything else
/// is not a declaration — a wrong guess here would install a package under a
/// kind it does not have.
fn is_declared_hook(value: &Value) -> bool {
    match value {
        Value::String(path) => !path.trim().is_empty(),
        Value::Object(map) => !map.is_empty(),
        _ => false,
    }
}

fn manifest_provider_ids(manifest: &Value) -> Vec<String> {
    let Some(magpie) = manifest.get("magpie") else {
        return Vec::new();
    };
    for key in ["providers", "provider_ids"] {
        if let Some(providers) = magpie.get(key).and_then(Value::as_array) {
            return providers
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect();
        }
    }
    Vec::new()
}

/// Which hook wins when a package exposes more than one. Provider is the one
/// that becomes a routing target; the rest are capability packages.
fn primary_kind(kinds: &[String]) -> Option<&str> {
    [
        "provider",
        "middleware",
        "tools",
        "search",
        "routing",
        "page",
        "agent",
    ]
    .into_iter()
    .find(|candidate| kinds.iter().any(|kind| kind == candidate))
}

/// Whether the registry entry for a package carries a boolean flag (withdrawn).
fn registry_entry_flag(payload: &str, package: &str, flag: &str) -> bool {
    let Ok(registry) = serde_json::from_str::<Value>(payload) else {
        return false;
    };
    registry
        .get("plugins")
        .and_then(Value::as_array)
        .and_then(|plugins| {
            plugins
                .iter()
                .find(|entry| entry.get("package").and_then(Value::as_str) == Some(package))
        })
        .and_then(|entry| entry.get(flag))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn registry_providers(payload: &str, package: &str) -> Result<Vec<String>, ApiError> {
    let registry: Value = serde_json::from_str(payload)
        .map_err(|_| PackageError::new(502, "MARKET_REGISTRY_INVALID").api())?;
    let plugins = registry
        .get("plugins")
        .and_then(Value::as_array)
        .ok_or_else(|| PackageError::new(502, "MARKET_REGISTRY_INVALID").api())?;
    let entry = plugins
        .iter()
        .find(|entry| entry.get("package").and_then(Value::as_str) == Some(package))
        .ok_or_else(|| PackageError::new(404, "PACKAGE_NOT_IN_MARKET").api())?;
    let providers = entry
        .get("providers")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .filter(|id| !id.trim().is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Ok(providers)
}

/// The npm registry base. The persisted mirror switch selects between the
/// operator's primary registry and the China mirror; both are validated the
/// same way. An explicit environment value still defines each side.
fn registry_base(state: &GatewayContext) -> Result<reqwest::Url, ApiError> {
    let mirror = state.store.market_mirror().map_err(ApiError::storage)?;
    let value = if mirror {
        std::env::var("GATEWAY_NPM_MIRROR")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_NPM_MIRROR.to_owned())
    } else {
        std::env::var("GATEWAY_NPM_REGISTRY")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_REGISTRY.to_owned())
    };
    parse_registry_url(&value)
}

fn parse_registry_url(value: &str) -> Result<reqwest::Url, ApiError> {
    let url = reqwest::Url::parse(value.trim())
        .map_err(|_| PackageError::new(500, "PACKAGE_REGISTRY_CONFIG_INVALID").api())?;
    let secure = url.scheme() == "https";
    let loopback_http = url.scheme() == "http" && is_loopback(&url);
    if !secure && !loopback_http {
        return Err(PackageError::new(500, "PACKAGE_REGISTRY_CONFIG_INVALID")
            .detail("registry must use https (http is allowed only on loopback)")
            .api());
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(PackageError::new(500, "PACKAGE_REGISTRY_CONFIG_INVALID").api());
    }
    Ok(url)
}

/// The community `dist` branch base(s). The first is used first; the second, when
/// present, is the retry base (the configured mirror, or the primary when the
/// mirror switch is on). Both must end in `/` so `Url::join` keeps `tgz/...`
/// under the configured directory.
fn dist_bases(state: &GatewayContext) -> Result<(reqwest::Url, Option<reqwest::Url>), ApiError> {
    let primary = std::env::var("GATEWAY_PLUGIN_DIST_URL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_DIST_BASE.to_owned());
    let mirror = std::env::var("GATEWAY_PLUGIN_DIST_MIRROR")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let on = state.store.market_mirror().map_err(ApiError::storage)?;
    if on {
        let mirror = mirror.unwrap_or_else(|| DEFAULT_DIST_MIRROR.to_owned());
        let mirror = parse_dist_url(&mirror)?;
        let primary = parse_dist_url(&primary)?;
        return Ok((mirror, Some(primary)));
    }
    let primary = parse_dist_url(&primary)?;
    let fallback = match mirror {
        Some(value) => parse_dist_url(&value).ok(),
        None => None,
    };
    Ok((primary, fallback))
}

fn parse_dist_url(value: &str) -> Result<reqwest::Url, ApiError> {
    let mut text = value.trim().to_owned();
    if !text.ends_with('/') {
        text.push('/');
    }
    let url = reqwest::Url::parse(&text)
        .map_err(|_| PackageError::new(500, "PACKAGE_DIST_CONFIG_INVALID").api())?;
    let secure = url.scheme() == "https";
    let loopback_http = url.scheme() == "http" && is_loopback(&url);
    if !secure && !loopback_http {
        return Err(PackageError::new(500, "PACKAGE_DIST_CONFIG_INVALID")
            .detail("dist base must use https (http is allowed only on loopback)")
            .api());
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(PackageError::new(500, "PACKAGE_DIST_CONFIG_INVALID").api());
    }
    Ok(url)
}

fn http_client() -> Result<reqwest::Client, ApiError> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        // Metadata URLs are never followed: a registry document naming a
        // different host is a configuration error, not a download to chase.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| PackageError::new(500, "PACKAGE_CLIENT_UNAVAILABLE").api())
}

/// The client used to fetch a tarball body.
///
/// Separate from [`http_client`] because a tarball redirect is normal and
/// expected: `registry.npmmirror.com` answers with a 302 to `cdn.npmmirror.com`
/// for every package, so refusing redirects made the mirror switch — the default
/// for a China network — fail every install with "tarball status 302 Found".
///
/// Following it is still bounded. Each hop is checked by [`redirect_target_ok`]:
/// https only, and no loopback, private, link-local or cloud-metadata address.
/// The bytes are then bound to the registry's own `sha512` integrity value, so a
/// host that answers with something else fails the digest check rather than being
/// installed. The publisher can move the body; it cannot change what the bytes
/// must hash to.
fn tarball_client(base: &reqwest::Url) -> Result<reqwest::Client, ApiError> {
    let base = base.clone();
    reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= MAX_TARBALL_REDIRECTS {
                return attempt.error("too many redirects");
            }
            match redirect_target_ok(attempt.url(), &base) {
                Ok(()) => attempt.follow(),
                Err(()) => attempt.error("redirect target is not allowed"),
            }
        }))
        .build()
        .map_err(|_| PackageError::new(500, "PACKAGE_CLIENT_UNAVAILABLE").api())
}

/// How many hops a tarball download may take.
///
/// npm's own CDN takes one. Three leaves room for a registry that redirects to a
/// CDN that redirects once more, without letting a chain walk anywhere.
const MAX_TARBALL_REDIRECTS: usize = 3;

/// Whether a tarball redirect may be followed.
///
/// The host may change — that is the whole point of a CDN redirect — but the
/// scheme may not drop to plaintext, and the destination may not be this machine
/// or a network only reachable from it. A package index is third-party data; it
/// must not be able to make the gateway fetch from `169.254.169.254` or from a
/// service on the operator's LAN.
fn redirect_target_ok(url: &reqwest::Url, base: &reqwest::Url) -> Result<(), ()> {
    // Plaintext is refused except on loopback, matching `validate_tarball_url`:
    // a local registry (a test fixture or a self-hosted mirror) is allowed to
    // speak http, and nowhere else is.
    let loopback_http = url.scheme() == "http" && is_loopback(url) && is_loopback(base);
    if url.scheme() != "https" && !loopback_http {
        return Err(());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(());
    }
    match url.host() {
        Some(url::Host::Ipv4(ip)) => {
            // Loopback is allowed only when the configured base is itself
            // loopback, which the scheme check above already established.
            let blocked = (ip.is_loopback() && !is_loopback(base))
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || ip.is_multicast();
            if blocked {
                return Err(());
            }
        }
        Some(url::Host::Ipv6(ip)) => {
            let blocked = (ip.is_loopback() && !is_loopback(base))
                || ip.is_unspecified()
                || ip.is_multicast()
                || ip.to_ipv4_mapped().is_some_and(|mapped| {
                    (mapped.is_loopback() && !is_loopback(base))
                        || mapped.is_private()
                        || mapped.is_link_local()
                })
                // Unique-local (fc00::/7) and link-local (fe80::/10).
                || (ip.segments()[0] & 0xfe00) == 0xfc00
                || (ip.segments()[0] & 0xffc0) == 0xfe80;
            if blocked {
                return Err(());
            }
        }
        Some(url::Host::Domain(domain)) => {
            // A name is resolved by the OS, so the address cannot be inspected
            // here; the names that must never be followed are refused outright.
            let lower = domain.to_ascii_lowercase();
            let blocked = (lower == "localhost" && !is_loopback(base))
                || (lower.ends_with(".localhost") && !is_loopback(base))
                || lower.ends_with(".local")
                || lower.ends_with(".internal")
                || lower == "metadata.google.internal";
            if blocked {
                return Err(());
            }
        }
        None => return Err(()),
    }
    Ok(())
}

/// npm's version endpoint, e.g. `https://registry.npmjs.org/@scope%2Fname/1.2.3`.
fn version_url(
    base: &reqwest::Url,
    package: &str,
    version: &str,
) -> Result<reqwest::Url, ApiError> {
    let encoded = package.replace('/', "%2F");
    let raw = format!(
        "{}/{}/{}",
        base.as_str().trim_end_matches('/'),
        encoded,
        version
    );
    let url = reqwest::Url::parse(&raw)
        .map_err(|_| PackageError::new(500, "PACKAGE_REGISTRY_CONFIG_INVALID").api())?;
    if url.host_str() != base.host_str() || url.scheme() != base.scheme() {
        return Err(PackageError::new(500, "PACKAGE_REGISTRY_CONFIG_INVALID").api());
    }
    Ok(url)
}

async fn fetch_metadata(
    client: &reqwest::Client,
    url: &reqwest::Url,
    base: &reqwest::Url,
    package: &str,
    version: &str,
) -> Result<VersionMetadata, ApiError> {
    let response = client
        .get(url.clone())
        .send()
        .await
        .map_err(|_| PackageError::new(502, "PACKAGE_REGISTRY_UNREACHABLE").api())?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(PackageError::new(404, "PACKAGE_VERSION_NOT_FOUND").api());
    }
    if !response.status().is_success() {
        return Err(PackageError::new(502, "PACKAGE_REGISTRY_FAILED")
            .detail(format!("registry status {}", response.status()))
            .api());
    }
    let body = read_body_capped(response, MAX_METADATA_BYTES, "PACKAGE_METADATA_TOO_LARGE").await?;
    let value: Value = serde_json::from_slice(&body)
        .map_err(|_| PackageError::new(502, "PACKAGE_METADATA_INVALID").api())?;
    if value.get("name").and_then(Value::as_str) != Some(package)
        || value.get("version").and_then(Value::as_str) != Some(version)
    {
        return Err(PackageError::new(422, "PACKAGE_IDENTITY_MISMATCH")
            .detail("registry metadata names a different package or version")
            .api());
    }
    let dist = value
        .get("dist")
        .and_then(Value::as_object)
        .ok_or_else(|| PackageError::new(502, "PACKAGE_METADATA_INVALID").api())?;
    let integrity = dist
        .get("integrity")
        .and_then(Value::as_str)
        .filter(|value| sha512_digest(value).is_some())
        .ok_or_else(|| {
            PackageError::new(422, "PACKAGE_INTEGRITY_MISSING")
                .detail("the registry did not publish a sha512 integrity value")
                .api()
        })?
        .to_owned();
    let tarball = dist
        .get("tarball")
        .and_then(Value::as_str)
        .ok_or_else(|| PackageError::new(422, "PACKAGE_TARBALL_MISSING").api())?;
    validate_tarball_url(tarball, base)?;
    let has_install_scripts =
        value
            .get("scripts")
            .and_then(Value::as_object)
            .is_some_and(|scripts| {
                ["preinstall", "install", "postinstall"]
                    .iter()
                    .any(|key| scripts.contains_key(*key))
            });
    Ok(VersionMetadata {
        integrity,
        tarball: tarball.to_owned(),
        has_install_scripts,
    })
}

fn validate_tarball_url(raw: &str, base: &reqwest::Url) -> Result<(), ApiError> {
    let url = reqwest::Url::parse(raw)
        .map_err(|_| PackageError::new(422, "PACKAGE_TARBALL_INVALID").api())?;
    let https = url.scheme() == "https";
    let loopback_http = url.scheme() == "http" && is_loopback(&url) && is_loopback(base);
    if !https && !loopback_http {
        return Err(PackageError::new(422, "PACKAGE_TARBALL_INVALID")
            .detail("tarball must use https, or loopback http for a local registry")
            .api());
    }
    if url.host_str() != base.host_str()
        || url.port_or_known_default() != base.port_or_known_default()
    {
        return Err(PackageError::new(422, "PACKAGE_TARBALL_INVALID")
            .detail("tarball origin is not the configured registry origin")
            .api());
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(PackageError::new(422, "PACKAGE_TARBALL_INVALID").api());
    }
    Ok(())
}

async fn fetch_dist_metadata(
    client: &reqwest::Client,
    base: &reqwest::Url,
    package: &str,
    version: &str,
    fallback: Option<&reqwest::Url>,
) -> Result<VersionMetadata, ApiError> {
    let body = dist_index_body(client, base, fallback).await?;
    let index: Value = serde_json::from_slice(&body)
        .map_err(|_| PackageError::new(502, "PACKAGE_DIST_INDEX_INVALID").api())?;
    let entry = index
        .get("packages")
        .and_then(|packages| packages.get(package))
        .and_then(|package| package.get("versions"))
        .and_then(|versions| versions.get(version))
        .ok_or_else(|| PackageError::new(404, "PACKAGE_VERSION_NOT_FOUND").api())?;
    let file = entry
        .get("file")
        .and_then(Value::as_str)
        .filter(|file| !file.is_empty())
        .ok_or_else(|| PackageError::new(502, "PACKAGE_DIST_INDEX_INVALID").api())?;
    let integrity = entry
        .get("integrity")
        .and_then(Value::as_str)
        .filter(|value| sha512_digest(value).is_some())
        .ok_or_else(|| {
            PackageError::new(422, "PACKAGE_INTEGRITY_MISSING")
                .detail("the dist index did not publish a sha512 integrity value")
                .api()
        })?
        .to_owned();
    let manifest = entry.get("manifest").filter(|value| value.is_object());
    if manifest.is_some_and(|manifest| {
        manifest
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| name != package)
            || manifest
                .get("version")
                .and_then(Value::as_str)
                .is_some_and(|value| value != version)
    }) {
        return Err(PackageError::new(422, "PACKAGE_IDENTITY_MISMATCH")
            .detail("dist index names a different package or version")
            .api());
    }
    let tarball = base
        .join(file)
        .map_err(|_| PackageError::new(502, "PACKAGE_DIST_INDEX_INVALID").api())?;
    validate_tarball_url(tarball.as_str(), base)?;
    let has_install_scripts = manifest
        .and_then(|manifest| manifest.get("scripts"))
        .and_then(Value::as_object)
        .is_some_and(|scripts| {
            ["preinstall", "install", "postinstall"]
                .iter()
                .any(|key| scripts.contains_key(*key))
        });
    Ok(VersionMetadata {
        integrity,
        tarball: tarball.to_string(),
        has_install_scripts,
    })
}

async fn download_tarball(
    client: &reqwest::Client,
    base: &reqwest::Url,
    metadata: &VersionMetadata,
    fallback: Option<&reqwest::Url>,
) -> Result<Vec<u8>, ApiError> {
    validate_tarball_url(&metadata.tarball, base)?;
    let primary = reqwest::Url::parse(&metadata.tarball)
        .map_err(|_| PackageError::new(502, "PACKAGE_TARBALL_UNREACHABLE").api())?;
    let response = match client.get(primary.clone()).send().await {
        // A 404 from the primary is "this host does not carry the artefact", the
        // same situation as an unreachable host: the fallback may still have it.
        Ok(response) if response.status() != reqwest::StatusCode::NOT_FOUND => response,
        _ => {
            // The dist host may be unreachable on this network; the configured
            // fallback serves the same path and the sha512 check below still binds
            // the bytes to the index's integrity value.
            let Some(mirror) = fallback else {
                return Err(PackageError::new(502, "PACKAGE_TARBALL_UNREACHABLE").api());
            };
            let base_path = base.path().trim_start_matches('/');
            let suffix = primary.path().trim_start_matches('/');
            let suffix = suffix.strip_prefix(base_path).unwrap_or(suffix);
            let mirrored = mirror
                .join(suffix)
                .map_err(|_| PackageError::new(502, "PACKAGE_TARBALL_UNREACHABLE").api())?;
            client
                .get(mirrored)
                .send()
                .await
                .map_err(|_| PackageError::new(502, "PACKAGE_TARBALL_UNREACHABLE").api())?
        }
    };
    if !response.status().is_success() {
        return Err(PackageError::new(502, "PACKAGE_TARBALL_UNREACHABLE")
            .detail(format!("tarball status {}", response.status()))
            .api());
    }
    let bytes = read_body_capped(response, MAX_TARBALL_BYTES, "PACKAGE_TOO_LARGE").await?;
    let expected = sha512_digest(&metadata.integrity)
        .ok_or_else(|| PackageError::new(422, "PACKAGE_INTEGRITY_MISSING").api())?;
    let actual = Sha512::digest(&bytes);
    if expected.as_slice() != actual.as_slice() {
        return Err(PackageError::new(422, "PACKAGE_INTEGRITY_MISMATCH").api());
    }
    Ok(bytes)
}

async fn read_body_capped(
    response: reqwest::Response,
    cap: usize,
    too_large: &'static str,
) -> Result<Vec<u8>, ApiError> {
    read_body_capped_public(response, cap)
        .await
        .map_err(|error| {
            // Keep the caller's own "too large" code; every other failure is a
            // transport problem and reads the same either way.
            if error.body.error.code == "PACKAGE_TOO_LARGE" {
                PackageError::new(413, too_large).api()
            } else {
                error
            }
        })
}

/// Read a response body up to `cap` bytes, refusing a larger one.
///
/// Public so the GitHub path can share it: a repository tarball goes through the
/// same size bound as an npm one.
pub(crate) async fn read_body_capped_public(
    mut response: reqwest::Response,
    cap: usize,
) -> Result<Vec<u8>, ApiError> {
    if response
        .content_length()
        .is_some_and(|length| length > cap as u64)
    {
        return Err(PackageError::new(413, "PACKAGE_TOO_LARGE").api());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| {
        // Naming the cause turns "the install failed" into something the
        // operator can act on: a reset connection, a read that ran out of time.
        PackageError::new(502, "PACKAGE_DOWNLOAD_FAILED")
            .detail(format!("the download stopped early: {error}"))
            .api()
    })? {
        if body.len() + chunk.len() > cap {
            return Err(PackageError::new(413, "PACKAGE_TOO_LARGE").api());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Enumerate a gzip tar without writing anything to disk.
///
/// Only `package/...` regular files and directories are accepted. Symlinks,
/// hardlinks, devices, absolute paths, `..`, and Windows separators are refused;
/// the caller's caps bound both decompressed size and file count.
fn inspect_tarball(
    bytes: &[u8],
    package: &str,
    version: &str,
    check_version: bool,
) -> Result<Inspected, ApiError> {
    let decoder = flate2::read::GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|_| PackageError::new(422, "PACKAGE_ARCHIVE_INVALID").api())?;
    let mut files = Vec::new();
    let mut requires = BTreeSet::new();
    let mut manifest: Option<Value> = None;
    let mut total: u64 = 0;
    for entry in entries {
        let mut entry =
            entry.map_err(|_| PackageError::new(422, "PACKAGE_ARCHIVE_INVALID").api())?;
        let kind = entry.header().entry_type();
        // GitHub's codeload tarballs carry a `pax_global_header` entry: an
        // extended header holding the commit id, not a file. It has no content
        // and no path, so it is skipped rather than treated as a link or device.
        if kind == tar::EntryType::XGlobalHeader {
            continue;
        }
        if !(kind.is_file() || kind.is_dir()) {
            return Err(PackageError::new(422, "PACKAGE_ARCHIVE_UNSAFE")
                .detail("links and special entries are not accepted")
                .api());
        }
        let path = entry
            .path()
            .map_err(|_| PackageError::new(422, "PACKAGE_ARCHIVE_UNSAFE").api())?;
        // A directory entry carries no content, and the archive's own root
        // (`package/` or `<owner>-<repo>-<sha>/`) is a directory with a single
        // path component. Only files need a package-relative path.
        if kind.is_dir() {
            continue;
        }
        let sanitized = sanitized_tar_path(&path)?;
        let size = entry.header().size().unwrap_or(0);
        total = total.saturating_add(size);
        if total > MAX_EXTRACTED_BYTES {
            return Err(PackageError::new(413, "PACKAGE_TOO_LARGE")
                .detail("decompressed contents exceed the limit")
                .api());
        }
        if files.len() >= MAX_FILES {
            return Err(PackageError::new(413, "PACKAGE_TOO_MANY_FILES").api());
        }
        if files.contains(&sanitized) {
            return Err(PackageError::new(422, "PACKAGE_ARCHIVE_INVALID")
                .detail("tarball contains a duplicate path")
                .api());
        }
        files.push(sanitized.clone());
        if sanitized == "package/package.json" {
            if size as usize > MAX_MANIFEST_BYTES {
                return Err(PackageError::new(413, "PACKAGE_MANIFEST_TOO_LARGE").api());
            }
            let mut content = Vec::new();
            entry
                .by_ref()
                .take(MAX_MANIFEST_BYTES as u64 + 1)
                .read_to_end(&mut content)
                .map_err(|_| PackageError::new(422, "PACKAGE_ARCHIVE_INVALID").api())?;
            if content.len() > MAX_MANIFEST_BYTES {
                return Err(PackageError::new(413, "PACKAGE_MANIFEST_TOO_LARGE").api());
            }
            if content.len() as u64 != size {
                return Err(PackageError::new(422, "PACKAGE_ARCHIVE_INVALID")
                    .detail("package.json is shorter than its tar header declares")
                    .api());
            }
            let parsed: Value = serde_json::from_slice(&content)
                .map_err(|_| PackageError::new(422, "PACKAGE_MANIFEST_INVALID").api())?;
            if !parsed.is_object() {
                return Err(PackageError::new(422, "PACKAGE_MANIFEST_INVALID").api());
            }
            manifest = Some(parsed);
        } else if is_script(&sanitized) {
            // Read the source as data and record the host modules it names. The
            // scan never evaluates the file; it exists so the UI can say why a
            // package cannot run here instead of implying it might.
            let mut content = Vec::new();
            entry
                .by_ref()
                .take(size + 1)
                .read_to_end(&mut content)
                .map_err(|_| PackageError::new(422, "PACKAGE_ARCHIVE_INVALID").api())?;
            if content.len() as u64 != size {
                return Err(PackageError::new(422, "PACKAGE_ARCHIVE_INVALID")
                    .detail("a script is shorter than its tar header declares")
                    .api());
            }
            requires.extend(scan_required_capabilities(&String::from_utf8_lossy(
                &content,
            )));
        } else {
            // Read the entry to its end so a forged size cannot hide extra bytes.
            let copied = std::io::copy(&mut entry.by_ref().take(size + 1), &mut std::io::sink())
                .map_err(|_| PackageError::new(422, "PACKAGE_ARCHIVE_INVALID").api())?;
            if copied > size {
                return Err(PackageError::new(422, "PACKAGE_ARCHIVE_INVALID").api());
            }
            if copied != size {
                return Err(PackageError::new(422, "PACKAGE_ARCHIVE_INVALID")
                    .detail("an entry is shorter than its tar header declares")
                    .api());
            }
        }
    }
    let manifest = manifest.ok_or_else(|| {
        PackageError::new(422, "PACKAGE_MANIFEST_MISSING")
            .detail("tarball has no package/package.json")
            .api()
    })?;
    // The package name must always match: a tarball must not be installed under
    // someone else's name. The version is compared only for an npm/dist
    // install — a repository install's version is the commit, so the package's
    // own `version` field (whatever the author last published) is unrelated to
    // what was asked for.
    let manifest_name = manifest.get("name").and_then(Value::as_str);
    if manifest_name != Some(package) {
        return Err(PackageError::new(422, "PACKAGE_IDENTITY_MISMATCH")
            .detail("package/package.json names a different package")
            .api());
    }
    if check_version && manifest.get("version").and_then(Value::as_str) != Some(version) {
        return Err(PackageError::new(422, "PACKAGE_IDENTITY_MISMATCH")
            .detail("package/package.json names a different version")
            .api());
    }
    if !platform_allowed(manifest.get("os"), current_os())
        || !platform_allowed(manifest.get("cpu"), current_cpu())
    {
        return Err(PackageError::new(422, "PACKAGE_PLATFORM_UNSUPPORTED")
            .detail(format!(
                "package does not support {}/{}",
                current_os(),
                current_cpu()
            ))
            .api());
    }
    files.sort();
    files.dedup();
    Ok(Inspected {
        manifest,
        files,
        requires: requires.into_iter().collect(),
    })
}

fn is_script(path: &str) -> bool {
    [".js", ".mjs", ".cjs", ".ts", ".mts", ".cts"]
        .iter()
        .any(|extension| path.ends_with(extension))
}

/// Static capability inventory: quoted `node:` module specifiers and the two
/// global network entry points. Comments and prose are not counted because the
/// `node:` token must sit inside a JavaScript string quote.
fn scan_required_capabilities(source: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for (index, _) in source.match_indices("node:") {
        let quoted =
            index > 0 && matches!(source.as_bytes().get(index - 1), Some(b'"') | Some(b'\''));
        if !quoted {
            continue;
        }
        let module: String = source[index..]
            .chars()
            .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, ':' | '/' | '_' | '-'))
            .collect();
        if module.len() > "node:".len() {
            found.insert(module);
        }
    }
    if source.contains("fetch(") {
        found.insert("network:fetch".into());
    }
    if source.contains("WebSocket(") {
        found.insert("network:websocket".into());
    }
    found
}

/// Normalize a tar entry path to `package/<relative>`.
///
/// An npm tarball puts everything under `package/`. A codeload repository
/// tarball puts it under one directory named `<owner>-<repo>-<sha>/`. Both are
/// accepted and reported in the same `package/…` form, so every later check
/// (manifest at `package/package.json`, the entry resolver, the file list) works
/// on either without a second code path.
fn sanitized_tar_path(path: &std::path::Path) -> Result<String, ApiError> {
    let raw = path.to_string_lossy();
    if raw.contains('\\') || raw.starts_with('/') || raw.contains('\0') {
        return Err(PackageError::new(422, "PACKAGE_ARCHIVE_UNSAFE").api());
    }
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::Normal(part) => {
                let part = part.to_string_lossy();
                if part == ".." {
                    return Err(PackageError::new(422, "PACKAGE_ARCHIVE_UNSAFE").api());
                }
                parts.push(part.into_owned());
            }
            _ => return Err(PackageError::new(422, "PACKAGE_ARCHIVE_UNSAFE").api()),
        }
    }
    if parts.len() < 2 {
        return Err(PackageError::new(422, "PACKAGE_ARCHIVE_UNSAFE")
            .detail("every entry must live inside the package directory")
            .api());
    }
    // `package/…` is the npm shape; anything else is the repository shape, whose
    // single top-level directory is the package root. A repository tarball has
    // exactly one such directory, so this cannot merge two packages.
    if parts[0] == "package" {
        return Ok(parts.join("/"));
    }
    let mut normalised = Vec::with_capacity(parts.len());
    normalised.push("package".to_owned());
    normalised.extend(parts.into_iter().skip(1));
    Ok(normalised.join("/"))
}

fn manifest_declares_install_script(manifest: &Value) -> bool {
    manifest
        .get("scripts")
        .and_then(Value::as_object)
        .is_some_and(|scripts| {
            ["preinstall", "install", "postinstall"]
                .iter()
                .any(|key| scripts.contains_key(*key))
        })
}

fn platform_allowed(list: Option<&Value>, current: &str) -> bool {
    let Some(values) = list.and_then(Value::as_array) else {
        return true;
    };
    let mut positive = false;
    for value in values.iter().filter_map(Value::as_str) {
        if let Some(negated) = value.strip_prefix('!') {
            if negated.eq_ignore_ascii_case(current) {
                return false;
            }
        } else {
            positive = true;
            if value.eq_ignore_ascii_case(current) {
                return true;
            }
        }
    }
    !positive
}

fn current_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    }
}

fn current_cpu() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x64"
    } else if cfg!(target_arch = "aarch64") {
        "arm64"
    } else if cfg!(target_arch = "x86") {
        "ia32"
    } else {
        "arm"
    }
}

fn is_loopback(url: &reqwest::Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

fn sha512_digest(integrity: &str) -> Option<Vec<u8>> {
    integrity.split_whitespace().find_map(|token| {
        token
            .strip_prefix("sha512-")
            .and_then(|encoded| STANDARD.decode(encoded).ok())
            .filter(|digest| digest.len() == 64)
    })
}

/// The execution fingerprint a package connection must name: a digest over the
/// identity the install already proved (name, exact version, content sha256).
/// Deterministic, so it can be recomputed on both sides and compared.
pub fn execution_fingerprint_for(package: &str, version: &str, sha256: &str) -> String {
    let material = format!(
        "v1
{}
{}
{}",
        package,
        version,
        sha256.to_ascii_lowercase()
    );
    format!("fp1:{}", hex_sha256(material.as_bytes()))
}

fn hex_sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn switch_package(
    state: &GatewayContext,
    target: &InstalledPackage,
    expected_active: Option<&str>,
) -> Result<usize, ApiError> {
    let fingerprint = execution_fingerprint_for(&target.package, &target.version, &target.sha256);
    match state
        .store
        .switch_package_with_followers(target, expected_active, &fingerprint, now_ms())
        .map_err(ApiError::storage)?
    {
        PackageSwitch::Applied { migrated } => Ok(migrated),
        PackageSwitch::TargetMissing => Err(ApiError::new(404, "PACKAGE_NOT_FOUND")),
        PackageSwitch::ActiveChanged => Err(ApiError::new(409, "PACKAGE_ACTIVE_VERSION_CHANGED")),
    }
}

fn validate_package_name(name: &str) -> Result<(), PackageError> {
    let invalid = || PackageError::new(400, "PACKAGE_NAME_INVALID");
    if name.is_empty() || name.len() > MAX_NAME_BYTES || !name.is_ascii() {
        return Err(invalid());
    }
    let body = name.strip_prefix('@').unwrap_or(name);
    let (scope, bare) = match body.split_once('/') {
        Some((scope, bare)) => {
            if !name.starts_with('@') {
                return Err(invalid());
            }
            (Some(scope), bare)
        }
        None => (None, body),
    };
    if let Some(scope) = scope {
        if !valid_name_part(scope) {
            return Err(invalid());
        }
    }
    if !valid_name_part(bare) || bare.contains("..") {
        return Err(invalid());
    }
    Ok(())
}

fn valid_name_part(part: &str) -> bool {
    !part.is_empty()
        && !part.starts_with('.')
        && !part.starts_with('_')
        && part.chars().all(|ch| {
            ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '-' | '.' | '_' | '~')
        })
}

fn validate_exact_version(version: &str) -> Result<(), PackageError> {
    let invalid = || PackageError::new(400, "PACKAGE_VERSION_INVALID");
    if version.is_empty() || version.len() > MAX_VERSION_BYTES || !version.is_ascii() {
        return Err(invalid());
    }
    let (without_build, build) = match version.split_once('+') {
        Some((core, build)) => {
            if build.is_empty() || build.contains('+') {
                return Err(invalid());
            }
            (core, Some(build))
        }
        None => (version, None),
    };
    let (core, prerelease) = match without_build.split_once('-') {
        Some((core, pre)) => {
            if pre.is_empty()
                || pre.contains('-')
                    && !pre
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '.')
            {
                return Err(invalid());
            }
            (core, Some(pre))
        }
        None => (without_build, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() != 3 {
        return Err(invalid());
    }
    for part in parts {
        if part.is_empty() || !part.chars().all(|ch| ch.is_ascii_digit()) {
            return Err(invalid());
        }
        if part.len() > 1 && part.starts_with('0') {
            return Err(invalid());
        }
    }
    if let Some(pre) = prerelease {
        for identifier in pre.split('.') {
            if identifier.is_empty()
                || !identifier
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
            {
                return Err(invalid());
            }
            if identifier.chars().all(|ch| ch.is_ascii_digit())
                && identifier.len() > 1
                && identifier.starts_with('0')
            {
                return Err(invalid());
            }
        }
    }
    if let Some(build) = build {
        for identifier in build.split('.') {
            if identifier.is_empty()
                || !identifier
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
            {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod resumable_tests {
    use super::*;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A hand-written HTTP/1.1 server: the first answer advertises the whole
    /// length and then closes half-way, the way a flaky link or a proxy
    /// truncates the dist index. A Range request gets the missing tail. A raw
    /// socket is deliberate — hyper refuses to emit a mismatched Content-Length
    /// on the server side, which would hide the client behaviour under test.
    async fn truncated_then_range(full: Arc<Vec<u8>>) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buffer = [0u8; 2048];
                let read = socket.read(&mut buffer).await.unwrap();
                let request = String::from_utf8_lossy(&buffer[..read]).to_ascii_lowercase();
                let start = request
                    .lines()
                    .find_map(|line| line.strip_prefix("range: bytes="))
                    .and_then(|value| value.strip_suffix('-'))
                    .and_then(|value| value.trim().parse::<usize>().ok());
                match start {
                    Some(start) => {
                        let body = &full[start..];
                        let head = format!(
                            "HTTP/1.1 206 Partial Content
Content-Length: {}
Content-Range: bytes {}-{}/{}
Connection: close

",
                            body.len(),
                            start,
                            full.len() - 1,
                            full.len()
                        );
                        socket.write_all(head.as_bytes()).await.unwrap();
                        socket.write_all(body).await.unwrap();
                    }
                    None => {
                        let half = full.len() / 2;
                        let head = format!(
                            "HTTP/1.1 200 OK
Content-Length: {}
Connection: close

",
                            full.len()
                        );
                        socket.write_all(head.as_bytes()).await.unwrap();
                        socket.write_all(&full[..half]).await.unwrap();
                    }
                }
                let _ = socket.shutdown().await;
            }
        });
        port
    }

    #[tokio::test]
    async fn a_truncated_index_is_resumed_with_a_range_request() {
        let full = Arc::new(
            br#"{"packages":{"demo":{"versions":{"1.0.0":{"file":"tgz/demo-1.0.0.tgz"}}}}}"#
                .to_vec(),
        );
        let port = truncated_then_range(full.clone()).await;
        let client = reqwest::Client::new();
        let url = reqwest::Url::parse(&format!("http://127.0.0.1:{port}/index.json")).unwrap();
        let body = read_url_resumable(&client, &url, MAX_DIST_INDEX_BYTES)
            .await
            .expect("a dropped body is resumed, not surfaced as a failed install");
        assert_eq!(body, *full);
    }
}
