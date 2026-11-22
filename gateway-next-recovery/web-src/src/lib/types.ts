export type AuthKind = 'none' | 'bearer';
export interface Source {
  id: string; name: string; base_url: string; auth_kind: AuthKind;
  /** Adapter plugin bound to this source, e.g. `openai-compatible`. */
  plugin_id: string;
  provider_id?: string | null;
  enabled: boolean; allow_private: boolean; is_demo: boolean; models: string[];
  has_secret: boolean; status: string; last_error: string | null; updated_at: number;
}
export interface SourceInput {
  name: string; base_url: string; auth_kind: AuthKind; plugin_id?: string;
  /** Catalogue entry this source came from, when the operator picked one. */
  provider_id?: string | null;
  enabled: boolean;
  allow_private: boolean; models: string[]; secret?: string | null; clear_secret: boolean;
  verification?: VerificationSettings;
}
/** Manifest text is display-only; it never contains source credentials. */
export interface LocalizedText { default: string; translations?: Record<string, string> }
export type PluginFieldKind = 'text' | 'url' | 'secret' | 'number' | 'boolean' | { select: { options: string[] } };
export type HostBinding = 'base_url' | 'secret' | 'allow_private';
export interface PluginField {
  id: string; label: LocalizedText; kind: PluginFieldKind; required: boolean; sensitive: boolean;
  description?: LocalizedText | null; binding?: HostBinding | null;
  /** A starting value the manifest already knows, such as the vendor origin. */
  default?: string | null;
}
export interface PluginSchema { fields: PluginField[] }
export interface ModelPolicy { allow_custom: boolean; models: string[]; default_model?: string | null }
export interface ProtocolProfile {
  chat_path: string; models_path: string; auth_placement: 'bearer' | 'header' | 'cookie' | 'basic' | 'none';
  auth_header?: string | null; api_version_header?: string | null; api_version?: string | null;
}
/** Which capability area an adapter serves. Drives the console's grouping. */
export type PluginCategory = 'chat' | 'credential' | 'embedding' | 'retrieval' | 'other';
/** A registered adapter descriptor. Describes fields; never carries a credential. */
export interface Plugin {
  id: string; version: string; api_version: number; name: string;
  description: string | null; adapter_kind: string;
  /** Absent on older payloads; treated as `chat`. */
  category?: PluginCategory;
  chat: boolean; embeddings: boolean; streaming: boolean; tool_calling: boolean; vision: boolean;
  built_in: boolean; manifest: string | null;
  name_i18n?: LocalizedText; description_i18n?: LocalizedText | null;
  auth_schema?: PluginSchema; source_schema?: PluginSchema; protocol_profile?: ProtocolProfile;
  /** Which model names this profile accepts; a closed list when `allow_custom` is false. */
  model_policy?: ModelPolicy;
  runnable?: boolean; unavailable_reason?: string | null;
}
export interface SkippedPlugin { manifest: string; code: string }
export interface PluginList { plugins: Plugin[]; skipped: SkippedPlugin[] }
export interface AccessKey { id: string; label: string; prefix: string; enabled: boolean; created_at: number }
export interface KeyCreated { key: AccessKey; token: string }
/** Subscription account metadata. Credential bytes never leave the vault. */
export interface SubscriptionAccount {
  id: string;
  /** `claude_code` is only ever produced by the preset authorization flow. */
  platform: SubscriptionPlatform;
  name: string;
  status: 'active' | 'expiring' | 'expired' | 'invalid' | 'unknown' | string;
  expires_at: number | null;
  last_refresh_at: number | null;
  last_refresh_error: string | null;
  linked_sources: number;
  /** Ids of every source linked to this account (any enabled state). */
  linked_source_ids: string[];
  created_at: number;
  updated_at: number;
}
export type SubscriptionCredentialInput =
  | { kind: 'oauth2'; token_endpoint: string; client_id: string; client_secret?: string | null; refresh_token: string; scope?: string | null }
  | { kind: 'static_token'; token: string; expires_at?: number | null };
export interface SubscriptionInput {
  /** Only the generic platforms can be created by entering a credential. */
  platform: 'oauth2' | 'static_token';
  name: string;
  allow_private: boolean;
  credential: SubscriptionCredentialInput;
}
export type SubscriptionRefreshOutcome = 'renewed' | 'already_fresh' | 'not_refreshable';
/** Every connector kind this build can report; not every one is creatable here. */
export type SubscriptionPlatform = 'oauth2' | 'static_token' | 'claude_code';
/** Explicit model route: a stable alias pinned to one (source, model) pair. */
export interface InsightsWindow { seconds: number; since: number; until: number }

export interface InsightsCoverage {
  /** False only when retention has demonstrably dropped rows belonging to this window. */
  complete: boolean;
  oldest_retained: number | null;
  rows: number;
}

export interface ModelLoad {
  model: string;
  calls: number;
  succeeded: number;
  failed: number;
  cancelled: number;
  average_ms: number;
  slowest_ms: number;
  first_at: number;
  last_at: number;
  /** Running right now, from the process — a running request has no record yet. */
  in_flight: number;
  /** Highest concurrency this process has seen. Not a capacity: there is no per-model limit. */
  peak_in_flight: number;
}

export interface CallSummary {
  model: string; source_id: string; status: string; status_code: number;
  duration_ms: number; ttfb_ms: number | null; created_at: number;
}

export interface InsightsTotals { calls: number; succeeded: number; failed: number; cancelled: number }

export interface Insights {
  window: InsightsWindow;
  coverage: InsightsCoverage;
  models: ModelLoad[];
  calls: CallSummary[];
  totals: InsightsTotals;
  /** Successful calls that did not go to a demo source. */
  real_successes: number;
}

/** One selectable window length. Mirrors what the endpoint accepts. */
export type InsightsWindowKey = '1h' | '24h' | '7d';

export interface ModelRouteTarget { source_id: string; model: string }

export interface ModelRoute {
  alias: string;
  source_id: string;
  model: string;
  last_used_at: number | null;
  /** The chain in the order it will be tried; always at least one entry. */
  targets: ModelRouteTarget[];
}

/** PKCE authorization start: open the URL, the provider redirects to the gateway. */
export interface PkceStartInput {
  name: string; authorize_endpoint: string; token_endpoint: string; client_id: string;
  client_secret?: string | null; scope?: string | null; redirect_uri: string; allow_private: boolean;
}
export interface PkceStart { authorization_id: string; authorization_url: string; expires_in: number }
/** Device-code authorization start: show the code, then poll. */
export interface DeviceStartInput {
  name: string; device_authorization_endpoint: string; token_endpoint: string; client_id: string;
  client_secret?: string | null; scope?: string | null; allow_private: boolean;
}
export interface DeviceStart {
  authorization_id: string; user_code: string; verification_uri: string;
  interval_seconds: number; expires_in: number;
}
export interface DevicePoll { status: 'pending' | 'authorized'; interval_seconds?: number }
export interface Usage { input_tokens?: number | null; output_tokens?: number | null; total_tokens?: number | null }
export interface RequestRecord {
  id: string; source_id: string; model: string; key_id: string | null; status: string; status_code: number;
  error_code: string | null; stream: boolean; ttfb_ms: number | null;
  duration_ms: number; usage: Usage; created_at: number;
}
export interface Health {
  version: string; mode: string; database: string; encryption: string;
  sources: number; enabled_sources: number; requests: number;
  plugins: number; skipped_plugins: number;
  admin_auth_required: boolean; data_auth_required: boolean; limitations: string[];
}
export type VerificationStatus = 'available' | 'unavailable' | 'inconclusive' | 'stale';
export interface VerificationSettings { enabled: boolean; models: string[] }
export interface VerificationCheck {
  source_id: string; model: string; revision: string | number; status: VerificationStatus;
  checked_at: number; duration_ms: number; request_id: string; error_code: string | null;
}
export interface VerificationJob {
  id: string; batch_id: string; source_id: string; model: string; revision: string | number;
  automatic: boolean; status: string; created_at: number; request_id: string; error_code: string | null;
}
export interface VerificationBatch {
  id: string; source_id: string; trigger: string; status: string; total: number;
  queued: number; running: number; completed: number; cancelled: number; created_at: number; jobs: VerificationJob[];
}
export interface VerificationState {
  settings: VerificationSettings; revision: string | number; checks: VerificationCheck[];
  batches: VerificationBatch[]; automatic_attempts_today: number; daily_limit: number;
}
export interface SourceTest { status: VerificationStatus | 'verified'; model: string; request_id: string; applied: boolean }
/** Endpoint reachability probe: no completion tokens are spent. The three axes
 * (network, credential, model list) are reported separately on purpose. */
export interface EndpointProbe {
  reachable: boolean;
  auth: 'ok' | 'rejected' | 'unproven';
  models_endpoint: 'ok' | 'missing' | 'error' | 'untested';
  model_count: number;
  duration_ms: number;
  error_code: string | null;
  status_applied: boolean;
}
export interface ErrorBody { error: { code: string; message: string; request_id: string; retryable: boolean } }

/** Preset platform connector that ships with fixed endpoints (e.g. claude_code). */
/**
 * A platform the authorization-code flow can start.
 *
 * Deliberately not a closed union: the endpoint resolves the name against the
 * provider catalogue first and a compiled-in connector second, so any platform
 * whose manifest declares `login = "oauth"` works. Typing it as `'claude_code'`
 * forced the console to treat every catalogue OAuth platform (sub-claude,
 * sub-codex) as unsupported even though the backend handled them.
 */
export type PresetPlatform = string;

/** Platforms whose own device/redirect login this build implements. */
export type ProviderLoginId = string;
/**
 * A platform id accepted by the login endpoint.
 *
 * The two compiled-in connectors plus any catalogue entry whose `login` is
 * `device`: the backend checks the catalogue before falling back to a built-in
 * connector, so naming a provider id here is the general path.
 */
export type LoginPlatform = 'workbuddy' | 'cline' | (string & {});

export interface LoginStart {
  /** The flow id; poll and cancel address it. */
  login_id: string;
  platform: LoginPlatform;
  authorize_url: string;
  /** Operator-facing sentence describing what to do next. */
  instruction?: string;
  expires_in?: number;
  /**
   * Platform-specific extra. A device flow puts its short code and
   * verification URL here, because the shape differs per platform and the host
   * does not flatten it into the common response.
   */
  detail?: {
    user_code?: string | null;
    verification_uri?: string | null;
    /** Base64 PNG for a QR flow. Rendered directly, never fetched separately. */
    qr_png?: string | null;
  } | null;
}

export interface LoginPoll {
  status: 'pending' | 'authorized';
  authorize_url?: string;
  poll_after_ms?: number;
  warning?: string;
  account?: SubscriptionAccount;
}
export interface PresetStart { authorization_id: string; authorization_url: string; expires_in: number; redirect_uri: string; manual_code: boolean }

/** Where a source's credential comes from. Mirrors the provider catalogue. */
export type ProviderGroup = 'official' | 'sub' | 'client' | 'charity' | 'free' | 'custom';
/**
 * Whether the gateway can obtain the credential itself.
 *
 * `password` is the one kind that takes the operator's account password: the
 * platform publishes an RSA key, so a password can be exchanged for a session with
 * no captcha. Used once inside the request, never stored.
 */
export type LoginKind = 'one_click' | 'qr' | 'device' | 'oauth' | 'password' | 'manual' | 'none';
/** How a device flow answers "not yet". Qoder says 404, MiniMax says 400. */
export type DevicePending = 'status200' | 'status404' | 'status400_pending';
export interface ProviderLoginParams {
  client_id?: string | null; scopes?: string | null;
  device_authorization_endpoint?: string | null; authorize_endpoint?: string | null;
  token_endpoint?: string | null;
  pending?: DevicePending; poll_headers?: string[];
  redirect_uri?: string | null; token_direct_callback?: boolean;
}
/** A catalogue row: which platform this is, never a stored credential. */
export interface Provider {
  id: string; name: LocalizedText; group: ProviderGroup; login: LoginKind;
  base_url: string; login_url?: string | null; plugin_id: string;
  login_params?: ProviderLoginParams | null;
  models?: string[]; note?: LocalizedText | null;
}
export interface SkippedProvider { manifest: string; code: string }
export interface ProviderList { providers: Provider[]; skipped: SkippedProvider[] }
export interface ProviderGroupCount { group: ProviderGroup; count: number }

/** One per-source request adjustment. Declarative: delete, set or rename one
 *  canonical field. Never a general transformation. */
export interface AdjustmentRule {
  field: string;
  mode: 'delete' | 'set' | 'rename';
  value?: unknown;
  to?: string | null;
}

export interface ProbeModelsInput {
  provider_id?: string | null;
  base_url?: string | null;
  plugin_id?: string | null;
  /** Sent only for this call; never stored. */
  secret?: string | null;
  allow_private?: boolean;
}

export interface ProbeModelsReport {
  base_url: string;
  models: string[];
  status: string;
  duration_ms: number;
  error_code: string | null;
}

export interface RouteGroupMember { source_id: string; model: string }

export interface RouteGroup {
  name: string;
  description: string | null;
  /** Tried in order; the first whose source is enabled and still serves the model. */
  members: RouteGroupMember[];
}
