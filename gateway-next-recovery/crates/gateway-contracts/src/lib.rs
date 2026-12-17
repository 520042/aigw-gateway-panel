use gateway_domain::{AccessKey, AuthKind};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceInput {
    pub name: String,
    pub base_url: String,
    pub auth_kind: AuthKind,
    /// Adapter plugin for this source. Omitted means the built-in
    /// `openai-compatible` plugin, so existing clients keep working unchanged.
    #[serde(default)]
    pub plugin_id: Option<String>,
    /// Catalogue entry the source is created from, when it came from one.
    ///
    /// Optional on purpose: a hand-typed endpoint is a valid source, and a client
    /// that predates the catalogue must keep working. The host validates the id
    /// against the loaded catalogue and ignores an unknown one rather than
    /// rejecting the source — the address and plugin are what decide behaviour.
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub allow_private: bool,
    #[serde(default)]
    pub models: Vec<String>,
    // None/empty = retain existing secret; clear_secret explicitly removes it.
    pub secret: Option<String>,
    #[serde(default)]
    pub clear_secret: bool,
    #[serde(default)]
    pub verification: Option<gateway_domain::VerificationSettings>,
    /// Per-source request adjustments. Omitted keeps the existing rules, so a
    /// client that does not know about them cannot erase them by editing a
    /// source. An empty array removes every rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adjustments: Option<Vec<serde_json::Value>>,
}
fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorDetail {
    pub code: String,
    pub message: String,
    pub request_id: String,
    pub retryable: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Health {
    pub version: String,
    pub mode: String,
    pub database: String,
    pub encryption: String,
    pub connections: usize,
    pub enabled_connections: usize,
    /// Legacy source rows are retained read-only; routing never uses them.
    pub legacy_sources_retired: bool,
    pub requests: usize,
    pub plugins: usize,
    pub skipped_plugins: usize,
    pub admin_auth_required: bool,
    pub data_auth_required: bool,
    pub limitations: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyInput {
    pub label: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyEnabledInput {
    pub enabled: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyCreated {
    pub key: AccessKey,
    pub token: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestInput {
    pub model: String,
}

/// Structured endpoint probe report.
///
/// The three axes are reported separately on purpose: a network failure says
/// nothing about the credential, a rejected credential says nothing about the
/// model list, and a working model list says nothing about chat completions or
/// any individual model. `status_applied` reports whether the derived source
/// health state was actually persisted — a lost race or storage failure must be
/// visible instead of being reported as a successful save.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EndpointProbeReport {
    /// Transport reached the upstream and returned an HTTP answer.
    pub reachable: bool,
    /// `ok` (accepted), `rejected` (upstream refused the credential),
    /// `unproven` (never got far enough to judge).
    pub auth: String,
    /// `ok`, `missing` (404 — path likely wrong), `error`, `untested`.
    pub models_endpoint: String,
    pub model_count: u32,
    pub duration_ms: u64,
    pub error_code: Option<String>,
    /// Whether the derived source health status was persisted.
    pub status_applied: bool,
}
