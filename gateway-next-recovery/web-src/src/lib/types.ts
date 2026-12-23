export type AuthKind = 'none' | 'bearer';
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
  streaming_only?: boolean; reranking?: boolean; logs_sensitive_data?: boolean;
  /** No model-list endpoint exists, so the console must not offer a sync. */
  static_models?: boolean;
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
  /** The post-login model pull, when this account was added through a login flow. */
  model_sync?: ModelSyncOutcome;
  /** Explicit connection binding and optional catalogue refresh from a login. */
  connection_sync?: {
    connections: {
      connection_id: string;
      status: 'bound' | 'bind_failed';
      model_sync?: { status: 'synced' | 'failed' | 'skipped'; model_count?: number; error_code?: string } | null;
    }[];
  } | null;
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
/** Built-in connectors or the provider id of a platform/package login. */
export type SubscriptionPlatform = 'oauth2' | 'static_token' | 'claude_code' | (string & {});
/** Explicit model route: a stable alias pinned to one (source, model) pair. */
/** `GET /api/v1/otlp`: whether the OTLP exporter runs and how it is doing. */
export interface OtlpStatus {
  enabled: boolean;
  endpoint: string | null;
  header_names: string[];
  sample_rate: number;
  queued: number;
  dropped: number;
  delivered: number;
  failed: number;
  last_error: string | null;
}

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
  /** Prompt size with both reporting conventions reconciled. */
  prompt_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  /** null when no source reported a cache count — not the same as 0%. */
  cache_hit_rate: number | null;
  /** Money over the calls that had a price, in US$. */
  cost_usd: number;
  /** Calls that had a price; below `calls`, the sum is a floor. */
  priced_calls: number;
  /** Output tokens per second of decode time; null when nothing measured time. */
  output_tps: number | null;
  /** Largest single prompt in the window (conventions reconciled). */
  largest_prompt: number;
  /** Widest context window any connection advertises for this model. */
  context_window: number | null;
  /** largest_prompt / context_window as a percentage; null when unknown. */
  context_used_pct: number | null;
}

/** One caller label's traffic in the window. `agent` is null when unnamed. */
export interface AgentLoad {
  agent: string | null;
  calls: number;
  succeeded: number;
  failed: number;
  cancelled: number;
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  cost_usd: number; priced_calls: number;
  last_at: number;
}

export interface CallSummary {
  model: string; source_id: string; status: string; status_code: number;
  duration_ms: number; ttfb_ms: number | null; created_at: number;
}

export interface InsightsTotals {
  calls: number; succeeded: number; failed: number; cancelled: number;
  prompt_tokens: number; cache_read_tokens: number; cache_write_tokens: number;
  cache_hit_rate: number | null;
  cost_usd: number; priced_calls: number;
  output_tps: number | null;
}

export interface Insights {
  window: InsightsWindow;
  coverage: InsightsCoverage;
  models: ModelLoad[];
  agents: AgentLoad[];
  calls: CallSummary[];
  totals: InsightsTotals;
  /** Successful calls that did not go to a demo source. */
  real_successes: number;
}

export interface PriceSummary { rows: number; fetched_at: number | null; source: string | null }
export interface PriceRefresh { rows: number; providers: number; models: number; fetched_at: number; source: string }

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
export interface Usage {
  input_tokens?: number | null; output_tokens?: number | null; total_tokens?: number | null;
  /** Prompt tokens the upstream served from its cache; null means it did not say. */
  cache_read_tokens?: number | null;
  /** Prompt tokens written into the upstream's cache (Anthropic families only). */
  cache_write_tokens?: number | null;
  /** True when `input_tokens` already counts the cached tokens (OpenAI families). */
  prompt_includes_cache?: boolean;
  /** Thinking tokens the upstream split out of `output_tokens`; null = not reported. */
  reasoning_tokens?: number | null;
}
export interface RequestRecord {
  id: string; source_id: string; model: string; key_id: string | null; status: string; status_code: number;
  error_code: string | null; stream: boolean; ttfb_ms: number | null;
  duration_ms: number; usage: Usage; created_at: number;
  /** The caller's `X-Magpie-Agent`, when it named one. */
  agent: string | null;
  /** The caller's `X-Magpie-Purpose` (a cache keep-alive, a probe, …). */
  purpose: string | null;
  /** US$ from the price known when the request finished; null = no price known. */
  cost_usd: number | null;
}
export interface MarketEntry {
  package: string; name: string; category: string; providers: string[];
  known_provider_ids: string[]; summary: { en?: string; zh?: string } | null;
  icon: string | null; community: boolean; replaces: string[] | null;
  license?: string | null; withdrawn?: boolean;
  supported: boolean; runnable: boolean; blocked_reason: string;
}
export interface MarketState {
  configured: boolean; source_url: string | null; fetched_at: number | null;
  stale: boolean; never_fetched: boolean; entries: MarketEntry[];
}
/** npm search metadata for one catalogue package (optional per package). */
export interface MarketStat {
  weekly_downloads: number | null; monthly_downloads: number | null;
  version: string | null; publisher: string | null;
  repository: string | null; updated: string | null;
}
export interface MarketStats {
  available: boolean; fetched_at: number | null;
  packages: Record<string, MarketStat>;
}
export interface TaggedPlugin {
  spec: string; package: string; repo: string | null; owner: string | null;
  stars: number | null; pushed: string | null; license: string | null;
  description: string | null; kind: string | null; icon: string | null;
}
export interface MarketTagged {
  available: boolean; generated: string | null; fetched_at: number;
  /** The address that answered. */
  source_url?: string | null;
  /** Set when the last refresh failed and `plugins` is the previous copy. */
  error?: string | null;
  plugins: TaggedPlugin[];
}
export interface PluginPageSession {
  token: string;
  expires_at: number;
  /** Prefix for the bridge and reads; carries the token. */
  base: string;
  /** What the frame loads: the package's own loopback service when it has one. */
  frame_url: string;
  service_port: number | null;
  /** Why the package's service did not start; the static page still opens. */
  service_error: string | null;
  page: {
    file: string; title?: unknown; icon?: unknown; permissions?: string[];
    service?: { port?: number; option?: string } | null;
    /** The console page this page takes the place of, when it asks to. */
    replaces?: string;
  };
}
/** A panel an enabled package adds to one of the console's own pages. */
export interface PluginPanelInfo {
  package_id: string;
  package: string;
  name: string;
  title: string | null;
  slot: 'agents' | 'usage' | 'settings' | 'provider';
  file: string;
  permissions: string[];
}
export interface PluginPanelsState {
  panels: PluginPanelInfo[];
  /** Enabled pages that take the place of a built-in page. */
  pages: PluginPageInfo[];
  /** Every enabled page package (with or without `replaces`); the sidebar lists these as clickable pages. */
  entries: PluginPageEntry[];
}

/** One enabled page package, as the sidebar's "plugin pages" group lists it. */
export interface PluginPageEntry {
  package_id: string;
  package: string;
  name: string;
  title: string | null;
  icon: string | null;
  /** The built-in page it takes the place of, when it declares one that this console has. */
  replaces: 'usage' | 'routing' | 'sessions' | 'library' | null;
  permissions: string[];
}
/** A page that stands where one of the console's own did. */
export interface PluginPageInfo {
  package_id: string;
  package: string;
  name: string;
  title: string | null;
  replaces: 'usage' | 'routing' | 'sessions' | 'library';
  permissions: string[];
}
/** A menu item a page adds to a provider or agent row. */
export interface PluginActionInfo {
  package_id: string;
  package: string;
  name: string;
  page_title: string | null;
  id: string;
  menu: 'provider' | 'agent';
  title: string | null;
  titles: Record<string, string>;
}
export interface PluginActionsState {
  actions: PluginActionInfo[];
}
export interface MarketMirror {
  on: boolean; npm_registry: string; dist_base: string; source: 'mirror' | 'primary';
}
export interface InstalledPackageManifest {
  name: string; version: string; kind: string; provider_ids: string[];
  has_install_scripts: boolean; os: string[] | null; cpu: string[] | null;
  description?: string | null; license?: string | null;
  /** Installed by explicit consent from npm without a registry listing. */
  unreviewed?: boolean;
  /** Quoted `node:` modules and global network entry points found statically. */
  requires?: string[];
  /** The page this package ships, if any. A provider may carry one as an accessory. */
  page?: { file: string; title?: string | null } | null;
  /** The package ships an agent module, so a local app can be configured from it. */
  agent?: boolean;
  /** The package declares `magpie.options`, so the console offers its editor. */
  has_options?: boolean;
  /** The package ships a routing module (`magpie.gateway`). */
  gateway?: boolean;
}
export interface InstalledPackage {
  id: string; package: string; version: string; integrity: string; sha256: string;
  size_bytes: number; installed_at: number; active: boolean; disabled_at: number | null;
  status: 'installed' | 'enabled' | 'disabled';
  manifest: InstalledPackageManifest; files: string[];
  /** Derived from name+version+sha256; a package connection must name it. */
  execution_fingerprint?: string;
  runnable: boolean; blocked_reason: string;
  /** Present only after the package's hooks or strategies have run. */
  activity?: PackageActivity;
}
/** What a package's hooks and strategies have done since this process started. */
export interface PackageActivity {
  requests: number; request_failures: number;
  responses: number; signins: number;
  strategies: number; strategy_failures: number;
  middleware: number; middleware_failures: number;
  middleware_events: number; middleware_event_failures: number;
  average_ms: number; last_error: string | null; last_at: number;
}
export interface PackageProviderModel {
  id: string; name: string; context_window: number | null; max_output_tokens: number | null;
  modalities: string[]; reasoning: boolean;
}
export interface PackageProvider {
  id: string; name: string; base_url: string; models: PackageProviderModel[];
}
export interface PackageModels {
  package: string; version: string; models: PackageProviderModel[];
  runnable: boolean; blocked_reason: string;
}
/** One package's option override, its declared defaults, and what runs. */
export interface PackageOptions {
  defaults: Record<string, unknown> | null;
  options: Record<string, unknown> | null;
  effective: Record<string, unknown>;
}

/** One key an agent's `connect` would write into an app's config file. */
export interface AgentChange {
  key: string;
  current: unknown;
  next: unknown;
}
export interface AgentFile {
  path: string;
  /** The path as the package declared it, with `~`/variables unexpanded. */
  display: string;
  format: string;
  supported: boolean;
  /** Why this build will not edit it: path_outside_home, format: yaml, … */
  reason: string | null;
  exists: boolean;
  changes: AgentChange[];
}
export interface AgentPreview {
  agent: { id: string; name: string };
  notice: string | null;
  gateway: { url: string; v1: string; key: string };
  models: { id: string; name: string }[];
  model_key: string | null;
  files: AgentFile[];
  paths_hash: string;
  /** Features of the agent this build does not write (library, launch, base). */
  not_applied: string[];
  warnings: string[];
}
export interface AgentApplied {
  applied: string[];
  backup: string;
  key_id: string;
  key_created: boolean;
  notice: string | null;
}
export interface AgentRestored {
  restored: string[];
  removed: string[];
  kept: { path: string; reason: string }[];
}
export interface PackageUpdate {
  package: string; current_version?: string; latest_version: string | null; latest_reported: string | null;
  source: 'npm' | 'dist'; installed_versions: string[]; update_available: boolean;
  error: string | null;
}
export interface PackageUpdates { packages: PackageUpdate[] }
/** Latest version offered by npm (or the dist index) for the install form. */
export interface PackageLatest { package: string; version: string; source: 'npm' | 'dist' }

export interface ModelCheckResult {
  model: string; outcome: 'available' | 'failed' | 'inconclusive';
  duration_ms: number; request_id: string | null; code: string | null;
}

export interface ProviderConnectionModel {
  model: string; display_name: string | null; owned_by: string | null;
  context_window: number | null; max_output_tokens: number | null;
  modalities: string[]; reasoning: boolean; free: boolean;
  /** The vendor's credit multiplier; 0 = none given. Never inferred from free. */
  rate?: number;
  status: 'available' | 'deprecated'; fetched_at: number | null;
  first_seen_at: number; last_seen_at: number;
  /** The price a request to this model would be charged at, if one is known. */
  price?: ModelPrice;
}

export interface ModelPrice {
  input: number; output: number | null;
  cache_read: number | null; cache_write: number | null;
  /** Rates past 200k prompt tokens, when the source prices them. */
  over_200k: { input: number; output: number | null; cache_read: number | null; cache_write: number | null } | null;
  source: 'catalogue' | 'models.dev';
}
export interface ProviderConnection {
  id: string; provider_id: string; display_name: string; site: string | null;
  implementation_kind: 'first_party' | 'package';
  implementation_id: string | null;
  package_name: string | null; package_version: string | null; package_sha256: string | null;
  execution_fingerprint: string | null;
  base_url: string | null; allow_private: boolean;
  auth_kind: 'none' | 'api_key' | 'oauth' | 'device' | 'cookie' | 'static_token';
  credential_ref: string | null; capabilities: string[];
  enabled: boolean;
  /** `error` is set by a failed call while the connection stays enabled; it is
   *  not the same as `disabled` and the console must not say it is. */
  status: 'unconfigured' | 'ready' | 'error' | 'disabled';
  last_error: string | null; revision: number; created_at: number; updated_at: number;
  /** Background daily check-in switch; manual check-in still works when false. */
  checkin_enabled: boolean;
}
export interface ProviderConnectionInput {
  provider_id: string; display_name: string; site?: string | null;
  implementation_kind: 'first_party' | 'package';
  implementation_id?: string | null;
  package?: { name: string; version: string; sha256: string; execution_fingerprint: string } | null;
  base_url?: string | null; allow_private?: boolean;
  auth_kind: ProviderConnection['auth_kind']; credential_ref?: string | null;
  secret?: string | null; capabilities?: string[]; enabled?: boolean;
  /** Models to seed when the vendor has no model list endpoint. */
  models?: string[];
}
/** One row of the Providers list's aggregate: catalogue size and freshness. */
export interface ProviderConnectionSummary {
  connection_id: string; models: number; last_synced_at: number | null;
}
/** A sign-in a package's own auth.methods[].authorize started. */
export interface PackageLoginStart {
  login_id: string; url: string; instructions: string; method: string;
}
/** Poll answer for a package sign-in. `account` is non-null only once. */
export interface PackageLoginPoll {
  status: 'pending' | 'authorized' | 'failed';
  provider_id: string;
  url?: string | null;
  instructions?: string | null;
  method?: string | null;
  error?: string | null;
  account?: SubscriptionAccount | null;
}
export interface PackageDescribe {
  package: string; version: string; provider: PackageProvider;
  runnable: boolean; blocked_reason: string;
}
export interface InstalledPackageList {
  packages: InstalledPackage[];
  /** `reason` is null when hooks can run; the code otherwise. */
  runtime: { supported: boolean; reason: string | null };
}
export interface RequestSkip {
  request_id: string; position: number; source_id: string; account_id: string;
  reason: string; created_at: number;
}
export interface RequestAttempt {
  request_id: string; position: number; source_id: string; account_id: string | null;
  model: string; status: 'success' | 'error'; status_code: number;
  error_code: string | null; duration_ms: number; created_at: number;
}
export interface Health {
  version: string; mode: string; database: string; encryption: string;
  connections: number; enabled_connections: number;
  /** Legacy source rows are retained read-only; routing never uses them. */
  legacy_sources_retired: boolean;
  requests: number;
  plugins: number; skipped_plugins: number;
  admin_auth_required: boolean; data_auth_required: boolean; limitations: string[];
}
/** Read-only G6 retirement summary. Counts only; no credential or ciphertext. */
export interface RetirementPreview {
  legacy_present: boolean;
  legacy: {
    sources: number; enabled_sources: number; source_models: number;
    source_accounts: number; source_account_models: number; source_adjustments: number;
    verification_batches: number; aliases: number; alias_legacy_targets: number;
    group_legacy_members: number; free_legacy_members: number; requests: number;
  };
  connections: { total: number; enabled: number; with_credential: number; models: number };
  accounts: { total: number; bound_to_connections: number; bound_to_legacy_sources: number };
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
    /**
     * The platform pins the callback to a local port, so the gateway bound one.
     *
     * When true the login can only finish on the machine the gateway runs on: the
     * platform sends the browser to `127.0.0.1:<port>`, which on any other device is
     * that device's own loopback. The console says so instead of offering a login
     * that silently cannot work.
     */
    loopback?: boolean;
    /** The exact callback the gateway declared. Shown so the operator can check it. */
    redirect_uri?: string | null;
  } | null;
}

export interface ModelSyncOutcome {
  /** Refreshed, static catalogue kept, or the exact step that failed. */
  status: 'synced' | 'kept' | 'bind_failed' | 'source_failed' | 'unavailable' | 'sync_failed';
  source_id: string;
  model_count: number;
  /** Stable code explaining why a refresh did not happen, when there was one. */
  error_code?: string | null;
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
/** One input the operator answers before a login starts (magpie's prompts). */
export interface LoginPrompt {
  key: string; kind: 'text' | 'password';
  label: LocalizedText;
  placeholder?: string | null;
}
/** One stable authorization method. `id` is what the console sends when starting it. */
export interface LoginMethod {
  id: string; kind: LoginKind;
  label?: LocalizedText | null;
  /** Inputs collected before the flow starts; answers ride on `inputs`. */
  prompts?: LoginPrompt[];
  params?: ProviderLoginParams | null;
  /** Host-computed: a manifest cannot make an unimplemented method runnable. */
  available: boolean;
}
/** A catalogue row: which platform this is, never a stored credential. */
export interface Provider {
  id: string; name: LocalizedText; group: ProviderGroup; login: LoginKind;
  base_url: string; login_url?: string | null; plugin_id: string;
  login_params?: ProviderLoginParams | null;
  /** Normalized by the host; absent payloads fall back to `login`. */
  methods?: LoginMethod[];
  models?: string[]; note?: LocalizedText | null;
  /** There is no catalogue to sync — a platform fact, not a missing feature. */
  static_models?: boolean;
  /** Catalogue path this platform uses, when it differs from the plugin default. */
  models_path?: string | null;
}
export interface SkippedProvider { manifest: string; code: string }
export interface ProviderList { providers: Provider[]; skipped: SkippedProvider[] }
export interface ProviderGroupCount { group: ProviderGroup; count: number }

/** A member's speed tier: `fast` sends `service_tier: priority`, `ultrafast`
 *  sends `service_tier: ultrafast`, `standard` sends nothing (magpie
 *  Group.Fast / Group.Ultra). */
export type GroupMemberTier = 'standard' | 'fast' | 'ultrafast';

/** One member the group sends in its vendor's fast mode. A member with no
 *  entry is standard. */
export interface RouteGroupTier {
  source_id: string;
  model: string;
  tier: 'fast' | 'ultrafast';
}

export interface RouteGroupMember {
  source_id: string;
  model: string;
  /** Only `weighted` reads it; 1..1000. */
  weight: number;
  /** False keeps the member in place but out of the planner's candidates. */
  enabled?: boolean;
  /** Fast-mode tier of this member; absent means standard. */
  tier?: GroupMemberTier;
}

/** How a group orders its members. `order` is the listed order. */
export type BuiltinStrategy = 'order' | 'rotate' | 'weighted' | 'expiring' | 'most_left' | 'cheap' | 'fast' | 'usage' | 'pace' | 'smart' | 'manual';
/** A built-in, or `<package short name>/<strategy>` from a gateway module. */
export type RouteStrategy = BuiltinStrategy | `${string}/${string}`;

/** What a group's strategy may name. */
export interface StrategyListing {
  builtin: BuiltinStrategy[];
  plugins: { id: string; name: string; package: string; package_id: string }[];
}

/** A group held as a member of another group. Expanded when a request is
 *  planned, with a depth cap and a cycle check on save. */
export interface NestedRouteGroup {
  name: string;
  /** Only `weighted` reads it; 1..1000, scaling what the inner group brings. */
  weight: number;
}

/** How a conversation is held to the member that answered it. */
export type GroupAffinity = 'off' | 'session' | 'turn' | 'auto' | 'strict';

/** One turn rule: conditions are ANDed; matching targets go first. */
export interface GroupRule {
  /** The turn's estimated length must be at least this. 0 means unset. */
  min_tokens: number;
  images: boolean;
  /** `on` means any reasoning; a level means at least that level. */
  effort: 'on' | 'low' | 'medium' | 'high' | 'xhigh' | 'max' | null;
  /** Agent labels (lower case) the caller must match. */
  agents: string[];
  targets: { source_id: string; model: string }[];
}

export interface RouteGroup {
  name: string;
  description: string | null;
  strategy: RouteStrategy;
  /** Ordered as the strategy puts them; the first callable one is used. */
  members: RouteGroupMember[];
  /** False keeps the group and its members but refuses a call naming it. */
  enabled: boolean;
  /** Place in the console list and in `/v1/models`, ascending. */
  position: number;
  /** `<provider>/<model glob>` members, optionally `free:`-prefixed. Expanded
   *  when a request is planned, so a model published later joins by itself. */
  patterns?: { pattern: string; weight: number }[];
  /** Other groups held as members, expanded at plan time. */
  nested?: NestedRouteGroup[];
  /** The one member a manual group sends every request to. */
  picked?: { source_id: string; model: string } | null;
  /** Whether a conversation stays on the member that answered it. */
  affinity?: GroupAffinity;
  /** Connection ids this group may use; empty means every connection. */
  accounts?: string[];
  /** Access key ids allowed to call this group; empty means any key. */
  keys?: string[];
  /** Ordered turn rules; matching rules put their targets first. */
  rules?: GroupRule[];
  /** Members sent in their vendor's fast mode (magpie Group.Fast / Group.Ultra). */
  tiers?: RouteGroupTier[];
  /** Present on `free`: how many members are eligible right now. */
  eligible?: number;
  /** Present on `free`: the hard ceiling the collector respects. */
  limit?: number;
}

/** A model in the aggregated catalogue, with the groups already using it. */
export interface CatalogueModel {
  model: string;
  display_name: string | null;
  owned_by: string | null;
  context_window: number | null;
  max_output_tokens: number | null;
  modalities: string[];
  reasoning: boolean;
  free: boolean;
  status: string;
  in_groups: { name: string; position: number }[];
  /** The effective price, when one is known; absent is not free. */
  price?: ModelPrice;
}

/** One connection and every model it lists, read from local state. */
export interface CatalogueConnection {
  id: string;
  provider_id: string;
  display_name: string;
  enabled: boolean;
  capabilities: string[];
  models: CatalogueModel[];
}

export interface ModelCatalogue {
  connections: CatalogueConnection[];
}

export interface FoundGroupMember {
  source_id: string;
  model: string;
  display_name: string;
  provider_id: string;
}

/** A group the gateway found: one model served by two or more providers. */
export interface FoundGroup {
  name: string;
  model: string;
  ref: string;
  providers: number;
  members: FoundGroupMember[];
}

export interface FoundGroups {
  on: boolean;
  groups: FoundGroup[];
  /** Provider ids kept out of every found group. */
  skip?: string[];
  /** Providers that could feed a found group, with whether each is skipped. */
  skippable?: { id: string; name: string; skipped: boolean }[];
  /** Found group names the operator switched off. */
  off?: string[];
}

/** A group as text one gateway hands to another. Members name providers, not
 *  this machine's connection ids, and carry no credentials. */
export interface SharedRouteGroup {
  format: 'gateway-next/route-group';
  version: number;
  name: string;
  description: string | null;
  strategy: string;
  members: { provider: string; model: string; weight: number }[];
  patterns?: { pattern: string; weight: number }[];
  /** Inner groups travel by name; the receiving machine must already have them. */
  nested?: { name: string; weight: number }[];
  /** A manual pick travels as provider/model. */
  picked?: { provider: string; model: string } | null;
  affinity?: GroupAffinity;
  /** Rules travel as provider/model targets; accounts and keys never travel. */
  rules?: {
    min_tokens: number;
    images: boolean;
    effort: string | null;
    agents: string[];
    targets: { provider: string; model: string }[];
  }[];
}

export interface GroupImportResult {
  name: string;
  members: number;
  patterns?: number;
  nested?: number;
  rules?: number;
  missing_rules?: number;
  picked?: boolean;
  missing: { provider?: string | null; model?: string | null }[];
  missing_groups?: { name: string }[];
  replaced: boolean;
}

/** One member as the gateway would actually try it. */
export interface GroupPlanMember {
  source_id: string;
  model: string;
  /** 0-based; position 0 is what the next call uses. */
  position: number;
  /** `unknown` means no reading exists — never folded into `spent`. */
  state: 'ready' | 'unknown' | 'spent' | 'cooling';
  reason: string;
  cooling_until: number | null;
  expires_at: number | null;
  left_share: number | null;
  provenance: string | null;
  read_at: number | null;
  /** The vendor's own report (percent of what it serves at once); null = unknown. */
  load: number | null;
  /** True when the report is above the configured threshold and pushed it last. */
  busy: boolean;
}

export interface GroupPlan {
  name: string;
  strategy: RouteStrategy;
  /** Present only when a plugin strategy could not be used; the order is listed then. */
  strategy_fallback: string | null;
  members: GroupPlanMember[];
  /** Nested groups whose members were expanded into `members`. */
  nested?: { name: string; weight: number }[];
  /** The group's manual pick, affinity and request-shaped controls. */
  picked?: { source_id: string; model: string } | null;
  affinity?: GroupAffinity;
  accounts?: string[];
  keys?: string[];
  rules?: GroupRule[];
}

/** One hourly point of a connection's allowance trend. */
export interface AllowanceHour {
  hour: number;
  /** Null means the vendor gave no share; that is not zero. */
  left_share: number | null;
}

/** An estimated burn rate. `null` when history is too short or the share is not falling. */
export interface AllowanceBurn {
  rate_per_hour: number;
  hours_left: number;
  samples: number;
  since: number;
}

export type AllowanceWarning = 'expiring_soon' | 'unused_before_expiry';

export interface AllowanceOutlookConnection {
  connection_id: string;
  display_name: string;
  provenance: string;
  read_at: number | null;
  known: boolean;
  spent: boolean;
  left_share: number | null;
  /** Null means the vendor reported no deadline — not that it never expires. */
  expires_at: number | null;
  hours_to_expiry: number | null;
  warning: AllowanceWarning | null;
  burn: AllowanceBurn | null;
  history: AllowanceHour[];
}

export interface AllowanceOutlook {
  generated_at: number;
  retention_hours: number;
  window_hours: number;
  connections: AllowanceOutlookConnection[];
}

export interface ConnectionUsageWindow {
  name: string;
  used: number | null;
  unit: string | null;
  resetsAt: number | null;
  runsOutAt: number | null;
  balance: number | null;
  /** The vendor says this window does not gate the account. */
  aside: boolean;
  /** Full does not stop the account: it goes on spending credits. */
  credits: boolean;
  display: string | null;
}

export interface UsageAction {
  id: string;
  label: string;
  /** A sentence to confirm before the action runs. */
  confirm?: string;
}

export interface ConnectionUsage {
  connection_id: string;
  /** Whether any installed package can read this platform's quota at all. */
  readable: boolean;
  read_at: number | null;
  provenance: string;
  plan: string | null;
  windows: ConnectionUsageWindow[];
  /** Usage-card buttons the package declared; they run only on a click. */
  actions?: UsageAction[];
  error: string | null;
  summary: {
    known: boolean;
    spent: boolean;
    left_share: number | null;
    expires_at: number | null;
    balance?: { amount: number; unit: string } | null;
  } | null;
}
