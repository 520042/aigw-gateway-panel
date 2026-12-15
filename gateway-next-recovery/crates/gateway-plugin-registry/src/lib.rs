//! Descriptor-only plugin discovery. This crate never loads or executes plugins.
//!
//! A manifest is a top-level `gateway_plugin_api::PluginDescriptor` in TOML.
//! Unknown fields (including credential values or executable settings) are
//! rejected. Diagnostics never retain manifest input or parser messages, so a
//! bad file can be reported to the console without echoing its contents.

pub mod providers;

use gateway_plugin_api::{
    AuthSchema, LocalizedText, ModelPolicy, PluginDescriptor, PluginError, PluginHealth,
    PluginHealthStatus, PluginId, ProtocolProfile, SourceSchema,
};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};
use thiserror::Error;

/// The shipped first-party manifest. Parsed through the same path as an
/// external manifest, so the file we ship is exercised by the validator.
pub const BUILT_IN_MANIFEST: &str = include_str!("../manifests/openai-compatible.toml");

/// One manifest is schema, not data; refuse absurd files before parsing.
const MAX_MANIFEST_BYTES: u64 = 256 * 1024;

/// Metadata only; the catalog validates this registration before accepting it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PluginRegistration {
    pub descriptor: PluginDescriptor,
    /// `None` for the compiled-in manifest, otherwise the manifest path.
    pub source: Option<PathBuf>,
}

impl PluginRegistration {
    pub fn new(descriptor: PluginDescriptor) -> Self {
        Self {
            descriptor,
            source: None,
        }
    }

    pub fn id(&self) -> &PluginId {
        &self.descriptor.id
    }

    pub fn validate(&self) -> Result<(), RegistryError> {
        self.descriptor.validate().map_err(|error| match error {
            PluginError::UnsupportedApiVersion { found, expected } => {
                RegistryError::UnsupportedApiVersion { found, expected }
            }
            // PluginError may contain arbitrary user-provided field strings.
            _ => RegistryError::InvalidDescriptor,
        })
    }
}

/// Deliberately excludes raw TOML and user-controlled validation messages.
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum RegistryError {
    #[error("registry I/O failed ({kind:?})")]
    Io { kind: io::ErrorKind },
    #[error("invalid plugin manifest")]
    InvalidManifest,
    #[error("manifest exceeds the size limit")]
    ManifestTooLarge,
    #[error("invalid plugin descriptor")]
    InvalidDescriptor,
    #[error("unsupported plugin API version {found}; expected {expected}")]
    UnsupportedApiVersion { found: u32, expected: u32 },
    #[error("duplicate plugin id `{id}`")]
    DuplicateId { id: PluginId },
}

impl From<io::Error> for RegistryError {
    fn from(error: io::Error) -> Self {
        Self::Io { kind: error.kind() }
    }
}

impl RegistryError {
    /// Stable machine code for the API, never a translated or echoed message.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io { .. } => "manifest_io_failed",
            Self::InvalidManifest => "manifest_invalid_toml",
            Self::ManifestTooLarge => "manifest_too_large",
            Self::InvalidDescriptor => "manifest_invalid_descriptor",
            Self::UnsupportedApiVersion { .. } => "manifest_api_version_unsupported",
            Self::DuplicateId { .. } => "manifest_duplicate_id",
        }
    }
}

/// One skipped file (or unreadable directory), without manifest contents.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SkippedManifest {
    pub path: PathBuf,
    pub reason: RegistryError,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PluginCatalogSummary {
    pub registered: usize,
    pub skipped: usize,
    pub status: PluginHealthStatus,
}

/// Machine-readable plugin row for the console. Contains no credentials and no
/// absolute host paths: `source` is `built_in` or the manifest file name.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct PluginSummary {
    pub id: String,
    pub version: String,
    pub api_version: u32,
    pub name: String,
    pub description: Option<String>,
    pub adapter_kind: String,
    /// Which capability area this adapter serves, so the console can group the
    /// inventory instead of printing one flat grid of every manifest.
    pub category: String,
    pub chat: bool,
    pub embeddings: bool,
    pub streaming: bool,
    /// The platform publishes no model-list endpoint, so a sync cannot work.
    /// The console hides the sync control instead of offering one that can only
    /// fail with `STATIC_MODEL_CATALOG`.
    pub static_models: bool,
    pub tool_calling: bool,
    pub vision: bool,
    pub built_in: bool,
    pub manifest: Option<String>,
    pub name_i18n: LocalizedText,
    pub description_i18n: Option<LocalizedText>,
    pub auth_schema: AuthSchema,
    pub source_schema: SourceSchema,
    pub protocol_profile: ProtocolProfile,
    /// Which model names this profile accepts. A profile with
    /// `allow_custom = false` is a closed list, so the console shows those names
    /// as choices rather than a free-text box that can only fail.
    pub model_policy: ModelPolicy,
    pub runnable: bool,
    pub unavailable_reason: Option<String>,
}

/// A manifest that could not be registered, reduced to what the console may show.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SkippedSummary {
    pub manifest: String,
    pub code: &'static str,
}

/// Response body of the plugin list endpoint.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct PluginList {
    pub plugins: Vec<PluginSummary>,
    pub skipped: Vec<SkippedSummary>,
}

/// Validated metadata, ordered by stable plugin ID. No runtime health probing.
#[derive(Clone, Debug, Default)]
pub struct PluginCatalog {
    registrations: BTreeMap<PluginId, PluginRegistration>,
    skipped: Vec<SkippedManifest>,
}

impl PluginCatalog {
    /// An empty catalog; use `with_builtins` for the standard built-in entry.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_builtins() -> Self {
        let mut catalog = Self::new();
        catalog
            .register(openai_compatible())
            .expect("valid built-in descriptor");
        catalog
    }

    /// Rejects invalid descriptors and duplicates without replacing old entries.
    pub fn register(&mut self, registration: PluginRegistration) -> Result<(), RegistryError> {
        registration.validate()?;
        let id = registration.id().clone();
        if self.registrations.contains_key(&id) {
            return Err(RegistryError::DuplicateId { id });
        }
        self.registrations.insert(id, registration);
        Ok(())
    }

    pub fn validate(&self) -> Result<(), RegistryError> {
        for registration in self.registrations.values() {
            registration.validate()?;
        }
        Ok(())
    }

    pub fn get(&self, id: impl AsRef<str>) -> Option<&PluginRegistration> {
        PluginId::new(id.as_ref())
            .ok()
            .and_then(|id| self.registrations.get(&id))
    }

    pub fn contains(&self, id: impl AsRef<str>) -> bool {
        self.get(id).is_some()
    }

    pub fn ids(&self) -> impl Iterator<Item = &PluginId> {
        self.registrations.keys()
    }

    pub fn len(&self) -> usize {
        self.registrations.len()
    }

    pub fn is_empty(&self) -> bool {
        self.registrations.is_empty()
    }

    pub fn skipped(&self) -> &[SkippedManifest] {
        &self.skipped
    }

    /// Catalog/discovery health only, not a claim that any adapter was executed.
    pub fn health(&self) -> PluginHealth {
        PluginHealth {
            status: if self.skipped.is_empty() {
                PluginHealthStatus::Healthy
            } else {
                PluginHealthStatus::Degraded
            },
            message: (!self.skipped.is_empty()).then(|| {
                LocalizedText::new(format!("{} plugin manifest(s) skipped", self.skipped.len()))
            }),
        }
    }

    pub fn summary(&self) -> PluginCatalogSummary {
        PluginCatalogSummary {
            registered: self.registrations.len(),
            skipped: self.skipped.len(),
            status: self.health().status,
        }
    }

    pub fn summaries(&self) -> Vec<PluginSummary> {
        self.registrations.values().map(plugin_summary).collect()
    }

    /// Skip reasons as stable codes plus the manifest file name.
    pub fn skipped_summaries(&self) -> Vec<SkippedSummary> {
        self.skipped
            .iter()
            .map(|entry| SkippedSummary {
                manifest: display_name(&entry.path),
                code: entry.reason.code(),
            })
            .collect()
    }

    /// Paths and credential placement for a plugin.
    ///
    /// `None` means the plugin is not registered. Callers must treat that as a
    /// failure rather than falling back: a source bound to a missing adapter has
    /// no defined upstream behaviour.
    pub fn transport_profile(&self, id: &str) -> Option<RelayProfile> {
        self.get(id)
            .map(|registration| RelayProfile::from(&registration.descriptor.protocol_profile))
    }

    /// Stable execution identity per registered plugin.
    ///
    /// Only semantics that decide where a request goes and how it is
    /// authenticated are encoded. Display text, translations, log field names,
    /// manifest paths and field ordering are excluded, so rewording a label must
    /// not invalidate previously verified models.
    pub fn execution_identities(&self) -> BTreeMap<String, String> {
        self.registrations
            .iter()
            .map(|(id, registration)| {
                (
                    id.as_str().to_owned(),
                    execution_identity(&registration.descriptor),
                )
            })
            .collect()
    }
}

/// Identity recorded for a source whose plugin is absent from the catalog.
///
/// Deliberately distinct from every readable identity, so such a source keeps
/// being invalidated instead of inheriting another plugin's results.
pub const MISSING_PLUGIN_IDENTITY: &str = "exec-v1:missing-plugin";

/// Bumped when host execution semantics change in a way manifests cannot express.
const HOST_EXECUTION_REVISION: u32 = 1;

fn execution_identity(descriptor: &PluginDescriptor) -> String {
    use gateway_plugin_api::{AuthPlacement, FieldBinding, FieldKind};
    use sha2::{Digest, Sha256};

    let capabilities = &descriptor.capabilities;
    let profile = &descriptor.protocol_profile;
    let (auth, source) = descriptor.effective_schemas();
    let mut fields: Vec<String> = auth
        .fields
        .iter()
        .chain(&source.fields)
        .map(|field| {
            let kind = match &field.kind {
                FieldKind::Text => "text".to_owned(),
                FieldKind::Url => "url".to_owned(),
                FieldKind::Secret => "secret".to_owned(),
                FieldKind::Number => "number".to_owned(),
                FieldKind::Boolean => "boolean".to_owned(),
                FieldKind::Select { options } => {
                    let mut options = options.clone();
                    options.sort();
                    format!("select:{options:?}")
                }
            };
            let binding = match field.binding {
                Some(FieldBinding::BaseUrl) => "base_url",
                Some(FieldBinding::Secret) => "secret",
                Some(FieldBinding::AllowPrivate) => "allow_private",
                None => "unsupported",
            };
            format!(
                "{}|{binding}|{kind}|{}|{}",
                field.id, field.required, field.sensitive
            )
        })
        .collect();
    fields.sort();
    let mut models = descriptor.model_policy.models.clone();
    models.sort();
    let auth_placement = match profile.auth_placement {
        AuthPlacement::Bearer => "bearer",
        AuthPlacement::Header => "header",
        AuthPlacement::Cookie => "cookie",
        AuthPlacement::Basic => "basic",
        AuthPlacement::None => "none",
    };
    let header = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::to_ascii_lowercase)
            .unwrap_or_default()
    };
    let mut canonical = String::new();
    // A fixed ordered list; the descriptor itself is never serialized because its
    // display fields would leak into the identity.
    for part in [
        format!("host:{HOST_EXECUTION_REVISION}"),
        format!("api:{}", descriptor.api_version),
        format!("version:{}", descriptor.version),
        format!("adapter:{:?}", descriptor.adapter_kind),
        format!("unavailable:{:?}", descriptor.unavailable_reason()),
        format!(
            // `streaming_only` decides whether a probe streams and whether a
            // non-streaming call is rewritten into one that gets aggregated, so
            // flipping it must invalidate previously verified models.
            "capabilities:chat={},stream={},streaming_only={},tools={},embeddings={},vision={}",
            capabilities.chat,
            capabilities.streaming,
            capabilities.streaming_only,
            capabilities.tool_calling,
            capabilities.embeddings,
            capabilities.vision
        ),
        format!(
            "models:allow_custom={},list={models:?},default={:?}",
            descriptor.model_policy.allow_custom, descriptor.model_policy.default_model
        ),
        format!(
            "profile:chat={},models={},auth={auth_placement},auth_header={},version_header={},version={:?}",
            profile.chat_path,
            profile.models_path,
            header(&profile.auth_header),
            header(&profile.api_version_header),
            profile.api_version
        ),
        format!("fields:{fields:?}"),
        format!(
            "request_fields:{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
            profile.request_fields.model,
            profile.request_fields.messages,
            profile.request_fields.stream,
            profile.request_fields.max_tokens,
            profile.request_fields.temperature,
            profile.request_fields.tools,
            profile.request_fields.tool_choice
        ),
        // `fixed` is a map, so iteration order is already stable.
        format!("request_fixed:{:?}", profile.request_fields.fixed),
    ] {
        canonical.push_str(&part);
        canonical.push('\n');
    }
    // Absent maps preserve the identity of existing manifests.
    if let Some(fields) = &profile.response_fields {
        canonical.push_str(&format!("response_fields:{fields:?}\n"));
    }
    let digest = Sha256::digest(canonical.as_bytes());
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    format!("exec-v1:{hex}")
}

/// Transport-level view of a protocol profile.
///
/// Deliberately a plain data copy: the relay crate must not depend on the plugin
/// crates, and this keeps the only shared vocabulary explicit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelayProfile {
    pub chat_path: String,
    pub models_path: String,
    /// How the ids are nested in the catalogue reply.
    pub models_shape: gateway_plugin_api::ModelCatalogShape,
    /// The catalogue names models by display name or alias rather than `id`.
    pub models_tolerant: bool,
    pub auth: RelayAuth,
    pub api_version_header: Option<String>,
    pub api_version: Option<String>,
    pub request_fields: RelayRequestFields,
    /// Id of the built-in adapter, when this platform needs one.
    pub adapter: Option<&'static str>,
    /// Headers the upstream requires on every request.
    pub fixed_headers: std::collections::BTreeMap<String, String>,
    /// The signing recipe, as declared. Kept as JSON because this crate must not
    /// depend on the transport crate (that would be a cycle); the structural
    /// checks that decide whether a scheme is usable have already run in the
    /// plugin contract, and the transport parses it when a request is sent.
    pub signing: Option<serde_json::Value>,
    /// Whether this platform's remote agent may act without the caller deciding.
    pub auto_approve_remote_actions: bool,
}

/// Renamed request slots, kept as plain strings so the relay stays independent.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RelayRequestFields {
    pub model: Option<String>,
    pub messages: Option<String>,
    pub stream: Option<String>,
    pub max_tokens: Option<String>,
    pub temperature: Option<String>,
    pub tools: Option<String>,
    pub tool_choice: Option<String>,
    pub fixed: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RelayAuth {
    Bearer,
    Header(String),
    /// A pasted browser cookie transcript, sent as the `Cookie` header.
    Cookie,
    /// `Authorization: Basic base64(key:secret)`.
    Basic,
    None,
}

impl From<&gateway_plugin_api::ProtocolProfile> for RelayProfile {
    fn from(profile: &gateway_plugin_api::ProtocolProfile) -> Self {
        use gateway_plugin_api::AuthPlacement;
        Self {
            chat_path: profile.chat_path.clone(),
            models_path: profile.models_path.clone(),
            models_shape: profile.models_shape,
            models_tolerant: profile.models_tolerant,
            auth: match profile.auth_placement {
                AuthPlacement::Bearer => RelayAuth::Bearer,
                // Validation guarantees a name is present for the header placement.
                AuthPlacement::Header => {
                    RelayAuth::Header(profile.auth_header.clone().unwrap_or_default())
                }
                AuthPlacement::Cookie => RelayAuth::Cookie,
                AuthPlacement::Basic => RelayAuth::Basic,
                AuthPlacement::None => RelayAuth::None,
            },
            adapter: profile.builtin_id.as_deref().map(|id| {
                // Leak a small, fixed set of ids so the profile can carry a
                // `&'static str` without owning a String per request. The set is
                // bounded by the compiled adapter list.
                Box::leak(id.to_owned().into_boxed_str()) as &'static str
            }),
            fixed_headers: profile.fixed_headers.clone(),
            api_version_header: profile.api_version_header.clone(),
            api_version: profile.api_version.clone(),
            // Passed through as declared; see the field's comment for why this
            // crate does not parse it.
            signing: profile.signing.clone(),
            auto_approve_remote_actions: profile.auto_approve_remote_actions,
            request_fields: RelayRequestFields {
                model: profile.request_fields.model.clone(),
                messages: profile.request_fields.messages.clone(),
                stream: profile.request_fields.stream.clone(),
                max_tokens: profile.request_fields.max_tokens.clone(),
                temperature: profile.request_fields.temperature.clone(),
                tools: profile.request_fields.tools.clone(),
                tool_choice: profile.request_fields.tool_choice.clone(),
                fixed: profile.request_fields.fixed.clone(),
            },
        }
    }
}

fn plugin_summary(registration: &PluginRegistration) -> PluginSummary {
    let descriptor = &registration.descriptor;
    let capabilities = &descriptor.capabilities;
    let (auth_schema, source_schema) = descriptor.effective_schemas();
    let unavailable_reason = descriptor.unavailable_reason();
    PluginSummary {
        id: descriptor.id.to_string(),
        version: descriptor.version.clone(),
        api_version: descriptor.api_version,
        name: descriptor.name.default.clone(),
        description: descriptor
            .description
            .as_ref()
            .map(|text| text.default.clone()),
        adapter_kind: match descriptor.adapter_kind {
            gateway_plugin_api::AdapterKind::OpenAiCompatible => "openai_compatible".into(),
            gateway_plugin_api::AdapterKind::Builtin => "builtin".into(),
            gateway_plugin_api::AdapterKind::Trusted => "trusted".into(),
            gateway_plugin_api::AdapterKind::Sidecar => "sidecar".into(),
        },
        category: descriptor.category.as_str().to_owned(),
        chat: capabilities.chat,
        embeddings: capabilities.embeddings,
        streaming: capabilities.streaming,
        static_models: capabilities.static_models,
        tool_calling: capabilities.tool_calling,
        vision: capabilities.vision,
        built_in: registration.source.is_none(),
        manifest: registration.source.as_deref().map(display_name),
        name_i18n: descriptor.name.clone(),
        description_i18n: descriptor.description.clone(),
        auth_schema,
        source_schema,
        protocol_profile: descriptor.protocol_profile.clone(),
        // The console needs this to offer a model picker instead of a free-text
        // box: with `allow_custom = false` only these names are accepted, and a
        // hand-typed guess fails at save time with PLUGIN_MODEL_NOT_ALLOWED.
        model_policy: descriptor.model_policy.clone(),
        runnable: unavailable_reason.is_none(),
        unavailable_reason: unavailable_reason.map(str::to_owned),
    }
}

/// Only the last path component: absolute host paths stay out of the API.
fn display_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || "manifest.toml".into(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Built-in registration; schemas describe fields, never credential values.
pub fn openai_compatible() -> PluginRegistration {
    PluginRegistration::new(openai_compatible_descriptor())
}

pub fn openai_compatible_descriptor() -> PluginDescriptor {
    toml::from_str(BUILT_IN_MANIFEST).expect("shipped plugin manifest is valid")
}

/// The plugin id every source binds to unless it names another one.
pub fn default_plugin_id() -> &'static str {
    "openai-compatible"
}

/// Discovers exact `plugin.toml` filenames recursively, in sorted path order.
/// Valid manifests extend the built-ins; each bad file is recorded once and
/// does not prevent other files from loading. An unreadable root is an error:
/// a configured plugin directory that vanished must not look like "no plugins".
/// Manifests are metadata, not executables, and symlinks are not followed.
pub fn load_manifest_dir_lenient(path: impl AsRef<Path>) -> Result<PluginCatalog, RegistryError> {
    let root = path.as_ref();
    fs::read_dir(root)?;
    let mut pending = vec![root.to_path_buf()];
    let mut manifests = Vec::new();
    let mut catalog = PluginCatalog::with_builtins();
    while let Some(directory) = pending.pop() {
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) => {
                catalog.skipped.push(SkippedManifest {
                    path: directory,
                    reason: error.into(),
                });
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    catalog.skipped.push(SkippedManifest {
                        path: directory.clone(),
                        reason: error.into(),
                    });
                    continue;
                }
            };
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => pending.push(path),
                Ok(kind) if kind.is_file() && entry.file_name() == "plugin.toml" => {
                    manifests.push(path)
                }
                Ok(_) => {}
                Err(error) => catalog.skipped.push(SkippedManifest {
                    path,
                    reason: error.into(),
                }),
            }
        }
    }
    manifests.sort();
    for path in manifests {
        let result = read_manifest(&path).and_then(|registration| catalog.register(registration));
        if let Err(reason) = result {
            catalog.skipped.push(SkippedManifest { path, reason });
        }
    }
    catalog.skipped.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(catalog)
}

fn read_manifest(path: &Path) -> Result<PluginRegistration, RegistryError> {
    if fs::metadata(path)?.len() > MAX_MANIFEST_BYTES {
        return Err(RegistryError::ManifestTooLarge);
    }
    let text = fs::read_to_string(path)?;
    // Do not preserve toml::de::Error: its Display/Debug contains source lines.
    let descriptor = toml::from_str(&text).map_err(|_| RegistryError::InvalidManifest)?;
    Ok(PluginRegistration {
        descriptor,
        source: Some(path.to_path_buf()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_plugin_api::API_VERSION;

    #[test]
    fn built_in_manifest_advertises_only_implemented_transports() {
        let descriptor = openai_compatible_descriptor();
        descriptor.validate().unwrap();
        assert_eq!(descriptor.id.as_str(), default_plugin_id());
        assert_eq!(descriptor.api_version, API_VERSION);
        assert!(descriptor.capabilities.chat);
        assert!(descriptor.capabilities.streaming);
        assert!(descriptor.capabilities.tool_calling);
        // The relay forwards canonical text chat; it must not claim more.
        assert!(!descriptor.capabilities.embeddings);
        assert!(!descriptor.capabilities.vision);
        assert!(!descriptor.capabilities.reranking);
        assert!(!descriptor.capabilities.logs_sensitive_data);
    }

    #[test]
    fn built_in_declares_sensitive_credential_field_without_a_value() {
        let descriptor = openai_compatible_descriptor();
        let api_key = descriptor
            .auth_schema
            .fields
            .iter()
            .find(|field| field.id == "api_key")
            .expect("api_key field declared");
        assert!(api_key.sensitive);
        // A descriptor describes the field; the contract has no slot for a value,
        // so a serialized plugin descriptor can never carry the credential itself.
        let rendered = toml::to_string(&descriptor).unwrap();
        let value: toml::Value = toml::from_str(&rendered).unwrap();
        let field = &value["auth_schema"]["fields"][0];
        for forbidden in ["value", "secret_value", "token_value", "credential"] {
            assert!(
                field.get(forbidden).is_none(),
                "descriptor must not carry {forbidden}"
            );
        }
    }

    #[test]
    fn default_id_is_registered_and_identifier_shaped() {
        let catalog = PluginCatalog::with_builtins();
        assert!(catalog.contains(default_plugin_id()));
        assert!(PluginId::new(default_plugin_id()).is_ok());
        assert!(!catalog.contains("no-such-plugin"));
    }

    #[test]
    fn summaries_expose_no_credentials_and_no_host_paths() {
        let directory = tempfile::tempdir().unwrap();
        write_manifest(directory.path(), "extra", &valid_manifest("extra-plugin"));
        let catalog = load_manifest_dir_lenient(directory.path()).unwrap();
        let summaries = catalog.summaries();
        assert_eq!(summaries.len(), 2);
        let built_in = summaries.iter().find(|row| row.built_in).unwrap();
        assert!(built_in.manifest.is_none());
        let external = summaries.iter().find(|row| !row.built_in).unwrap();
        assert_eq!(external.manifest.as_deref(), Some("plugin.toml"));
        let rendered = serde_json::to_string(&summaries).unwrap();
        assert!(!rendered.contains(&directory.path().to_string_lossy().to_string()));
    }

    #[test]
    fn summaries_keep_metadata_and_expose_effective_schemas_and_execution_status() {
        let mut catalog = PluginCatalog::with_builtins();
        let mut unavailable = openai_compatible_descriptor();
        unavailable.id = PluginId::new("trusted-plugin").unwrap();
        unavailable.adapter_kind = gateway_plugin_api::AdapterKind::Trusted;
        catalog
            .register(PluginRegistration::new(unavailable))
            .unwrap();
        let mut legacy = openai_compatible_descriptor();
        legacy.id = PluginId::new("legacy-plugin").unwrap();
        legacy.auth_schema.fields.clear();
        legacy.source_schema.fields.clear();
        catalog.register(PluginRegistration::new(legacy)).unwrap();
        let rows = catalog.summaries();
        let trusted = rows.iter().find(|row| row.id == "trusted-plugin").unwrap();
        assert!(!trusted.runnable);
        assert_eq!(
            trusted.unavailable_reason.as_deref(),
            Some("PLUGIN_RUNTIME_UNSUPPORTED")
        );
        let legacy = rows.iter().find(|row| row.id == "legacy-plugin").unwrap();
        assert!(legacy.runnable);
        assert_eq!(
            legacy.auth_schema.fields[0].binding,
            Some(gateway_plugin_api::FieldBinding::Secret)
        );
        assert_eq!(
            legacy.source_schema.fields[0].binding,
            Some(gateway_plugin_api::FieldBinding::BaseUrl)
        );
        assert_eq!(legacy.name_i18n.default, legacy.name);
        assert!(openai_compatible_descriptor().model_policy.allow_custom);
    }

    #[test]
    fn skipped_summaries_are_codes_not_contents() {
        let directory = tempfile::tempdir().unwrap();
        write_manifest(
            directory.path(),
            "leaky",
            "api_key = \"sk-live-do-not-echo\"\n",
        );
        let catalog = load_manifest_dir_lenient(directory.path()).unwrap();
        let skipped = catalog.skipped_summaries();
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].manifest, "plugin.toml");
        assert_eq!(skipped[0].code, "manifest_invalid_toml");
        let rendered = serde_json::to_string(&skipped).unwrap();
        assert!(!rendered.contains("sk-live-do-not-echo"));
    }

    #[test]
    fn transport_profile_reflects_the_manifest_and_never_defaults_for_unknown() {
        let catalog = PluginCatalog::with_builtins();
        let profile = catalog.transport_profile(default_plugin_id()).unwrap();
        assert_eq!(profile.chat_path, "chat/completions");
        assert_eq!(profile.models_path, "models");
        assert_eq!(profile.auth, RelayAuth::Bearer);

        // An unregistered plugin yields no profile, so callers must fail loudly
        // instead of silently using the stock OpenAI paths.
        assert!(catalog.transport_profile("no-such-plugin").is_none());
    }

    #[test]
    fn a_manifest_can_move_paths_and_credential_header_but_not_the_host() {
        let directory = tempfile::tempdir().unwrap();
        // Vendor-style upstream: different paths, credential in a custom header.
        let manifest = BUILT_IN_MANIFEST
            .replace(
                &format!("id = \"{}\"", default_plugin_id()),
                "id = \"vendor-adapter\"",
            )
            .replace(
                "auth_placement = \"bearer\"",
                "auth_placement = \"header\"\nauth_header = \"X-Api-Key\"\napi_version_header = \"X-Api-Version\"\napi_version = \"2024-06-01\"",
            )
            .replace("chat_path = \"chat/completions\"", "chat_path = \"v3/completions\"")
            .replace("models_path = \"models\"", "models_path = \"v3/models\"");
        write_manifest(directory.path(), "vendor", &manifest);

        let catalog = load_manifest_dir_lenient(directory.path()).unwrap();
        let profile = catalog.transport_profile("vendor-adapter").unwrap();
        assert_eq!(profile.chat_path, "v3/completions");
        assert_eq!(profile.models_path, "v3/models");
        assert_eq!(profile.auth, RelayAuth::Header("X-Api-Key".into()));
        assert_eq!(profile.api_version_header.as_deref(), Some("X-Api-Version"));
        assert_eq!(profile.api_version.as_deref(), Some("2024-06-01"));
        // The built-in plugin keeps its own profile: binding is per plugin.
        let built_in = catalog.transport_profile(default_plugin_id()).unwrap();
        assert_eq!(built_in.chat_path, "chat/completions");
        assert_eq!(built_in.auth, RelayAuth::Bearer);
    }

    #[test]
    fn a_manifest_cannot_declare_an_absolute_or_off_host_path() {
        let directory = tempfile::tempdir().unwrap();
        for (name, path) in [
            ("absolute", "/v1/chat/completions"),
            ("external", "https://evil.example/v1"),
            ("dotdot", "v1/../../admin"),
        ] {
            let manifest = BUILT_IN_MANIFEST
                .replace(
                    &format!("id = \"{}\"", default_plugin_id()),
                    &format!("id = \"{name}-adapter\""),
                )
                .replace(
                    "chat_path = \"chat/completions\"",
                    &format!("chat_path = \"{path}\""),
                );
            write_manifest(directory.path(), name, &manifest);
        }
        let catalog = load_manifest_dir_lenient(directory.path()).unwrap();
        for name in ["absolute", "external", "dotdot"] {
            assert!(
                catalog
                    .transport_profile(&format!("{name}-adapter"))
                    .is_none(),
                "{name} should not register"
            );
        }
        assert!(catalog
            .skipped_summaries()
            .iter()
            .all(|entry| entry.code == "manifest_invalid_descriptor"));
    }

    fn valid_manifest(id: &str) -> String {
        BUILT_IN_MANIFEST.replace(
            &format!("id = \"{}\"", default_plugin_id()),
            &format!("id = \"{id}\""),
        )
    }

    fn write_manifest(root: &Path, directory: &str, text: &str) -> PathBuf {
        let directory = root.join(directory);
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("plugin.toml");
        fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn request_field_maps_are_validated_and_reach_the_transport_profile() {
        let base = valid_manifest("mapped");
        let mapped = format!(
            "{base}\n[protocol_profile.request_fields]\nmodel = \"model_id\"\nmessages = \"conversation\"\n"
        );
        let directory = tempfile::tempdir().unwrap();
        write_manifest(directory.path(), "mapped", &mapped);
        let catalog = load_manifest_dir_lenient(directory.path()).unwrap();
        let profile = catalog.transport_profile("mapped").unwrap();
        assert_eq!(profile.request_fields.model.as_deref(), Some("model_id"));
        assert_eq!(
            profile.request_fields.messages.as_deref(),
            Some("conversation")
        );
        assert!(profile.request_fields.stream.is_none());

        // A path expression or duplicate target would make the body ambiguous.
        for invalid in [
            format!("{base}\n[protocol_profile.request_fields]\nmodel = \"a.b\"\n"),
            format!("{base}\n[protocol_profile.request_fields]\nmodel = \"same\"\nmessages = \"same\"\n"),
            format!("{base}\n[protocol_profile.request_fields]\nmodel = \"m\"\n[protocol_profile.request_fields.fixed]\nm = \"v\"\n"),
        ] {
            let directory = tempfile::tempdir().unwrap();
            write_manifest(directory.path(), "invalid", &invalid);
            let catalog = load_manifest_dir_lenient(directory.path()).unwrap();
            assert!(
                catalog.transport_profile("invalid").is_none(),
                "invalid request field map must not register"
            );
        }
    }

    fn identity_of(manifest: &str) -> String {
        let directory = tempfile::tempdir().unwrap();
        let path = write_manifest(directory.path(), "probe", manifest);
        let catalog = load_manifest_dir_lenient(directory.path()).unwrap();
        let descriptor: PluginDescriptor =
            toml::from_str(manifest).expect("identity fixture must parse");
        let identity = catalog
            .execution_identities()
            .remove(descriptor.id.as_str())
            .unwrap_or_else(|| panic!("fixture {} was not registered", path.display()));
        identity
    }

    #[test]
    fn cosmetic_edits_do_not_change_the_execution_identity() {
        let base = valid_manifest("cosmetic");
        let base_identity = identity_of(&base);
        let reworded = base
            .replace("OpenAI compatible", "Renamed adapter")
            .replace("API key", "Credential");
        assert_eq!(identity_of(&reworded), base_identity);
        // Reordering TOML keys is also purely cosmetic.
        let reordered = base.replace("version = \"1.0.0\"\n", "").replace(
            "api_version = 1\n",
            "api_version = 1\nversion = \"1.0.0\"\n",
        );
        assert_eq!(identity_of(&reordered), base_identity);
    }

    #[test]
    fn streaming_only_changes_the_execution_identity() {
        // `streaming_only` rewrites requests and switches the aggregation path
        // on, so flipping it must invalidate previously verified models even
        // though every other manifest field stays the same.
        let base = valid_manifest("streaming-only");
        let base_identity = identity_of(&base);
        let flipped = base.replace("[capabilities]", "[capabilities]\nstreaming_only = true");
        assert_ne!(identity_of(&flipped), base_identity);
        // It is stable when unchanged, including when stated explicitly.
        assert_eq!(identity_of(&base), base_identity);
    }

    #[test]
    fn execution_semantics_change_the_identity() {
        let base = valid_manifest("semantic");
        let base_identity = identity_of(&base);
        for changed in [
            base.replace(
                "chat_path = \"chat/completions\"",
                "chat_path = \"v2/chat\"",
            ),
            base.replace("auth_placement = \"bearer\"", "auth_placement = \"none\""),
            base.replace("tool_calling = true", "tool_calling = false"),
            base.replace("required = true", "required = false"),
            base.replace("version = \"1.0.0\"", "version = \"1.0.1\""),
            format!("{base}\n[protocol_profile.request_fields]\nmodel = \"model_id\"\n"),
        ] {
            assert_ne!(identity_of(&changed), base_identity);
        }
    }

    #[test]
    fn response_paths_affect_execution_identity_not_declaration_order() {
        let base = valid_manifest("response-mapped")
            .replace("tool_calling = true", "tool_calling = false");
        let mapped = format!("{base}\n[protocol_profile.response_fields]\nchoices = '/result'\ncontent = '/answer'\nfinish_reason = '/done'\n");
        let reordered = format!("{base}\n[protocol_profile.response_fields]\ncontent = '/answer'\nfinish_reason = '/done'\nchoices = '/result'\n");
        assert_ne!(identity_of(&base), identity_of(&mapped));
        assert_ne!(
            identity_of(&mapped),
            identity_of(&mapped.replace("'/answer'", "'/text'"))
        );
        assert_eq!(identity_of(&mapped), identity_of(&reordered));
    }

    #[test]
    fn identity_never_contains_manifest_text_or_paths() {
        let identity = identity_of(&valid_manifest("secret-free"));
        assert!(identity.starts_with("exec-v1:"));
        assert!(!identity.contains("OpenAI"));
        assert!(!identity.contains("plugin.toml"));
        assert!(!identity.contains('/'));
    }
}
