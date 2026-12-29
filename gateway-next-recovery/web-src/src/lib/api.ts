import { adminToken, notifyAuthRequired } from './auth';
import type { AccessKey, MarketState, InstalledPackage, InstalledPackageList, PackageDescribe, PackageModels, PackageUpdates, PackageLatest, MarketStats, PriceSummary, PriceRefresh, ProviderConnection, ProviderConnectionInput, ProviderConnectionModel, ProviderConnectionSummary, RequestAttempt, RequestSkip, Insights, AllowanceOutlook, RouteGroup, RouteGroupMember, RouteStrategy, GroupAffinity, GroupPlan, GroupRule, RouteGroupTier, ConnectionUsage, InsightsWindowKey, DevicePoll, DeviceStart, DeviceStartInput, Health, KeyCreated, ModelRoute, ModelRouteTarget, PkceStart, PkceStartInput, ProviderGroupCount, ProviderList, LoginPoll, LoginPlatform, LoginStart, PluginList, PresetPlatform, PresetStart, RequestRecord, OtlpStatus, SubscriptionAccount, PackageLoginStart, PackageLoginPoll, MarketMirror, MarketTagged, RetirementPreview, PluginPageSession, PluginPanelsState, PluginActionsState, AgentPreview, AgentApplied, AgentRestored, StrategyListing, PackageOptions, ModelCatalogue, FoundGroups, SharedRouteGroup, GroupImportResult } from './types';
import type { MessageKey } from '../i18n';

export class ApiError extends Error {
  constructor(public status: number, public code: string, public requestId = '', public kind: MessageKey = 'httpError') {
    super(code);
    this.name = 'ApiError';
  }
}
export function object(value: unknown): Record<string, unknown> {
  return value !== null && typeof value === 'object' ? value as Record<string, unknown> : {};
}
export async function apiRequest(path: string, init: RequestInit = {}): Promise<Response> {
  const headers = new Headers(init.headers);
  if (!headers.has('Accept')) headers.set('Accept', 'application/json');
  if (init.body || ['POST', 'PUT', 'PATCH'].includes(init.method ?? '')) headers.set('Content-Type', 'application/json');
  const token = adminToken();
  if (token) headers.set('X-Gateway-Admin', token);
  let response: Response;
  try {
    response = await fetch(`/api/v1${path}`, { ...init, headers, credentials: 'same-origin', cache: 'no-store', redirect: 'error' });
  } catch (error) {
    if (init.signal?.aborted) throw error;
    throw new ApiError(0, 'NETWORK_ERROR', '', 'networkError');
  }
  init.signal?.throwIfAborted();
  if (response.status === 401 && token === adminToken()) notifyAuthRequired();
  if (!response.ok) {
    const data: unknown = await response.json().catch(() => null);
    const detail = object(object(data).error);
    throw new ApiError(response.status, typeof detail.code === 'string' ? detail.code : `HTTP_${response.status}`,
      typeof detail.request_id === 'string' ? detail.request_id : response.headers.get('X-Gateway-Request-Id') ?? '',
      response.status === 401 ? 'authError' : response.status === 403 ? 'forbidden' : 'httpError');
  }
  return response;
}
async function json<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await apiRequest(path, init);
  if (response.status === 204) return undefined as T;
  try { return await response.json() as T; } catch { throw new ApiError(response.status, 'INVALID_JSON', '', 'unexpectedResponse'); }
}
const body = (value: unknown) => JSON.stringify(value);
const idPath = (kind: string, id: string) => `/${kind}/${encodeURIComponent(id)}`;
export const api = {
  health: (signal?: AbortSignal) => json<Health>('/health', { signal }),
  /** Read-only counts of retained legacy source rows; never contains credentials. */
  retirementPreview: (signal?: AbortSignal) => json<RetirementPreview>('/retirement/preview', { signal }),
  plugins: (signal?: AbortSignal) => json<PluginList>('/plugins', { signal }),
  market: () => json<MarketState>('/market'),
  marketStats: () => json<MarketStats>('/market/stats'),
  marketMirror: () => json<MarketMirror>('/market/mirror'),
  marketTagged: () => json<MarketTagged>('/market/tagged'),
  setMarketMirror: (on: boolean) => json<MarketMirror>('/market/mirror', { method: 'POST', body: body({ on }) }),
  refreshMarket: () => json<MarketState>('/market/refresh', { method: 'POST', body: body({}) }),
  priceSummary: () => json<PriceSummary>('/market/prices'),
  refreshPrices: () => json<PriceRefresh>('/market/prices/refresh', { method: 'POST', body: body({}) }),
  marketPackages: () => json<InstalledPackageList>('/market/packages'),
  marketPackageDetail: (id: string) => json<InstalledPackage & { readme: string; auth_methods: { type: string; label: string; provider_id?: string }[]; needs_node: boolean; methods_source?: 'runtime' | 'static'; providers_runtime?: { id: string; name: string; export: string; methods: { type: string; label: string; prompts?: { key: string; kind: string; message: string; placeholder: string }[] }[] }[] }>(idPath('market/packages', id)),
  removeMarketPackage: (id: string) => json<void>(idPath('market/packages', id), { method: 'DELETE' }),
  installMarketPackage: (packageName: string, version: string, options?: { allowUnlisted?: boolean; spec?: string }) => json<InstalledPackage>('/market/packages/install', { method: 'POST', body: body({ package: packageName, version, allow_unlisted: !!options?.allowUnlisted, spec: options?.spec }) }),
  enableMarketPackage: (id: string) => json<InstalledPackage>(`${idPath('market/packages', id)}/enable`, { method: 'POST' }),
  /** Mint a short-lived token for a page package's sandboxed frame. */
  openPluginPage: (id: string, file?: string) => json<PluginPageSession>(`${idPath('market/packages', id)}/page/open`, { method: 'POST', body: body({ file: file ?? null }) }),
  /** The panels enabled packages add to the console's own pages. */
  pluginPanels: () => json<PluginPanelsState>('/market/panels'),
  /** The menu items enabled pages add to provider and agent rows. */
  pluginActions: () => json<PluginActionsState>('/market/actions'),
  agentPreview: (id: string, input: { base_url?: string | null; model?: string | null }) => json<AgentPreview>(`${idPath('market/packages', id)}/agent/preview`, { method: 'POST', body: body(input) }),
  agentApply: (id: string, input: { confirm: true; paths_hash: string; base_url?: string | null; model?: string | null }) => json<AgentApplied>(`${idPath('market/packages', id)}/agent/apply`, { method: 'POST', body: body(input) }),
  agentRestore: (id: string) => json<AgentRestored>(`${idPath('market/packages', id)}/agent/restore`, { method: 'POST', body: body({ confirm: true }) }),
  /**
   * One declared read from inside a page frame.
   *
   * The frame's URLs are not under `/api/v1` and carry their own token, so this
   * deliberately bypasses `apiRequest`: the token authorises it, not the admin
   * header, and an iframe could not send that header anyway.
   */
  readPluginPage: async (base: string, name: string, params: unknown): Promise<unknown> => {
    const response = await fetch(`${base}/read`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', Accept: 'application/json' },
      body: JSON.stringify({ name, params }),
      credentials: 'same-origin',
      cache: 'no-store',
    });
    const data: unknown = await response.json().catch(() => null);
    if (!response.ok) {
      const detail = object(object(data).error);
      throw new ApiError(response.status, typeof detail.code === 'string' ? detail.code : `HTTP_${response.status}`,
        typeof detail.request_id === 'string' ? detail.request_id : '', 'httpError');
    }
    return object(data).data ?? null;
  },
  /** The options a page and its middleware/hooks share, read through its token. */
  readPluginPageOptions: async (base: string): Promise<unknown> => {
    const response = await fetch(`${base}/options`, {
      headers: { Accept: 'application/json' },
      credentials: 'same-origin',
      cache: 'no-store',
    });
    const data: unknown = await response.json().catch(() => null);
    if (!response.ok) {
      const detail = object(object(data).error);
      throw new ApiError(response.status, typeof detail.code === 'string' ? detail.code : `HTTP_${response.status}`,
        typeof detail.request_id === 'string' ? detail.request_id : '', 'httpError');
    }
    return object(data).options ?? {};
  },
  /** Save the options a page set; the same store the middleware reads. */
  savePluginPageOptions: async (base: string, value: unknown): Promise<unknown> => {
    const response = await fetch(`${base}/options`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json', Accept: 'application/json' },
      body: JSON.stringify(value),
      credentials: 'same-origin',
      cache: 'no-store',
    });
    const data: unknown = await response.json().catch(() => null);
    if (!response.ok) {
      const detail = object(object(data).error);
      throw new ApiError(response.status, typeof detail.code === 'string' ? detail.code : `HTTP_${response.status}`,
        typeof detail.request_id === 'string' ? detail.request_id : '', 'httpError');
    }
    return object(data).options ?? {};
  },
  disableMarketPackage: (id: string) => json<InstalledPackage>(`${idPath('market/packages', id)}/disable`, { method: 'POST' }),
  rollbackMarketPackage: (id: string, version?: string) => json<InstalledPackage>(`${idPath('market/packages', id)}/rollback`, { method: 'POST', body: body({ version }) }),
  describeMarketPackage: (id: string) => json<PackageDescribe>(`${idPath('market/packages', id)}/describe`, { method: 'POST', body: body({}) }),
  packageModels: (id: string, apiKey: string) => json<PackageModels>(`${idPath('market/packages', id)}/models`, { method: 'POST', body: body({ api_key: apiKey }) }),
  packageUpdates: () => json<PackageUpdates>('/market/packages/updates', { method: 'POST', body: body({}) }),
  // Package sign-in saves an account in the vault. Only an explicit connection
  // target is eligible for binding.
  startPackageLogin: (id: string, input: { provider_id: string; method_index: number; inputs?: Record<string, string>; connection_id?: string }) =>
    json<PackageLoginStart>(`${idPath('market/packages', id)}/login`, { method: 'POST', body: body(input) }),
  pollPackageLogin: (loginId: string) => json<PackageLoginPoll>(`/market/packages/logins/${encodeURIComponent(loginId)}`),
  cancelPackageLogin: (loginId: string) => json<{ cancelled: boolean }>(`/market/packages/logins/${encodeURIComponent(loginId)}/cancel`, { method: 'POST', body: body({}) }),
  submitPackageLoginCode: (loginId: string, code: string) => json<{ status: string }>(`/market/packages/logins/${encodeURIComponent(loginId)}/code`, { method: 'POST', body: body({ code }) }),
  savePackageAccount: (id: string, input: { provider_id: string; method_index: number; key: string; inputs?: Record<string, string>; name?: string; connection_id?: string }) =>
    json<SubscriptionAccount>(`${idPath('market/packages', id)}/account`, { method: 'POST', body: body(input) }),
  marketPackageLatest: (packageName: string) => json<PackageLatest>(`/market/packages/latest?package=${encodeURIComponent(packageName)}`),
  keys: (signal?: AbortSignal) => json<AccessKey[]>('/keys', { signal }),
  createKey: (label: string) => json<KeyCreated>('/keys', { method: 'POST', body: body({ label }) }),
  rotateKey: (id: string) => json<KeyCreated>(`${idPath('keys', id)}/rotate`, { method: 'POST' }),
  enableKey: (id: string, enabled: boolean) => json<AccessKey>(idPath('keys', id), { method: 'PATCH', body: body({ enabled }) }),
  deleteKey: (id: string) => json<void>(idPath('keys', id), { method: 'DELETE' }),
  subscriptions: (signal?: AbortSignal) => json<SubscriptionAccount[]>('/subscriptions', { signal }),
  refreshSubscription: (id: string) => json<{ outcome: 'renewed' | 'already_fresh' | 'not_refreshable'; account: SubscriptionAccount }>(`${idPath('subscriptions', id)}/refresh`, { method: 'POST', body: body({}) }),
  requests: (signal?: AbortSignal) => json<RequestRecord[]>('/requests', { signal }),
  otlp: (signal?: AbortSignal) => json<OtlpStatus>('/otlp', { signal }),
  otlpTest: () => json<{ ok: boolean; delivered: boolean; message: string }>('/otlp/test', { method: 'POST', body: body({}) }),
  /** The same rows as a CSV download. A Blob, not text: the browser's download
   *  path decides the encoding, and a 20k-row file is not parsed in JS. */
  requestsCsv: async (signal?: AbortSignal): Promise<Blob> => {
    const response = await apiRequest('/requests/export.csv', { signal });
    return response.blob();
  },
  requestAttempts: (id: string) => json<RequestAttempt[]>(`/requests/${encodeURIComponent(id)}/attempts`),
  requestSkips: (id: string) => json<RequestSkip[]>(`/requests/${encodeURIComponent(id)}/skips`),
  startPkceAuthorization: (input: PkceStartInput) => json<PkceStart>('/subscriptions/oauth/pkce', { method: 'POST', body: body(input) }),
  startDeviceAuthorization: (input: DeviceStartInput) => json<DeviceStart>('/subscriptions/oauth/device', { method: 'POST', body: body(input) }),
  pollDeviceAuthorization: (id: string) => json<DevicePoll>(`/subscriptions/oauth/device/${encodeURIComponent(id)}`),
  startPresetAuthorization: (input: { platform: PresetPlatform; name: string }) => json<PresetStart>('/subscriptions/oauth/preset', { method: 'POST', body: body(input) }),
  completePresetAuthorization: (input: { authorization_id: string; code: string }) => json<{ status: string }>('/subscriptions/oauth/preset/complete', { method: 'POST', body: body(input) }),
  // `login_id` / `password` are only used by a password platform; every other flow
  // ignores them, so one call shape serves all of them.
  // A password flow answers `authorized` with the account immediately; every other
  // flow answers with a pending LoginStart to poll. The caller must handle both.
  startPlatformLogin: (input: { platform: LoginPlatform; name: string; method?: string; login_id?: string; password?: string; inputs?: Record<string, string>; connection_id?: string }) => json<LoginStart | { status: 'authorized'; platform: string; account: SubscriptionAccount }>('/subscriptions/login', { method: 'POST', body: body(input) }),
  pollPlatformLogin: (id: string) => json<LoginPoll>(`/subscriptions/login/${encodeURIComponent(id)}`),
  // Deliver a callback the browser could not hand over directly. The whole URL, not
  // a code lifted out of it: the provider decides which parameter is the credential,
  // and the operator cannot know whether it wants `code`, `refreshToken` or `authCode`.
  submitLoginCallback: (id: string, callbackUrl: string) => json<{ status: 'received' | 'already_received'; poll_after_ms?: number }>(
    `/subscriptions/login/${encodeURIComponent(id)}/callback`,
    { method: 'POST', body: body({ callback_url: callbackUrl }) },
  ),
  cancelPlatformLogin: (id: string) => json<void>(`/subscriptions/login/${encodeURIComponent(id)}`, { method: 'DELETE' }),
  providers: (signal?: AbortSignal) => json<ProviderList>('/providers', { signal }),
  providerGroups: (signal?: AbortSignal) => json<ProviderGroupCount[]>('/providers/groups', { signal }),
  providerConnections: (signal?: AbortSignal) => json<ProviderConnection[]>('/provider-connections', { signal }),
  providerConnectionSummary: (signal?: AbortSignal) => json<{ connections: ProviderConnectionSummary[] }>('/provider-connections/summary', { signal }),
  createProviderConnection: (input: ProviderConnectionInput) => json<ProviderConnection>('/provider-connections', { method: 'POST', body: body(input) }),
  updateProviderConnection: (id: string, input: { capabilities?: string[]; credential_ref?: string; base_url?: string; enabled?: boolean; checkin_enabled?: boolean; secret?: string; auth_kind?: ProviderConnection['auth_kind'] }) =>
    json<ProviderConnection>(`${idPath('provider-connections', id)}`, { method: 'PATCH', body: body(input) }),
  deleteProviderConnection: (id: string) => json<void>(idPath('provider-connections', id), { method: 'DELETE' }),
  syncProviderConnection: (id: string) => json<ProviderConnectionModel[]>(`${idPath('provider-connections', id)}/sync`, { method: 'POST', body: body({}) }),
  checkProviderModel: (id: string, model: string) => json<import('./types').ModelCheckResult>(`${idPath('provider-connections', id)}/model-check`, { method: 'POST', body: body({ model }) }),
  providerConnectionModels: (id: string) => json<ProviderConnectionModel[]>(`${idPath('provider-connections', id)}/models`),
  connectionUsage: (id: string) => json<ConnectionUsage>(`${idPath('provider-connections', id)}/usage`),
  /** Runs the package's usage hook now. The only call that asks the vendor. */
  refreshConnectionUsage: (id: string) => json<ConnectionUsage>(`${idPath('provider-connections', id)}/usage/refresh`, { method: 'POST', body: body({}) }),
  /** Runs one of the usage card's buttons. Only ids the reading named. */
  connectionAction: (id: string, actionId: string) => json<{ ok: boolean; result?: { url?: string; message?: string } | null }>(`${idPath('provider-connections', id)}/usage/action`, { method: 'POST', body: body({ action_id: actionId }) }),
  connectionCheckin: (id: string) => json<Record<string, unknown>>(`${idPath('provider-connections', id)}/checkin`, { method: 'POST', body: body({}) }),
  connectionOptions: (id: string) => json<Record<string, unknown>>(`${idPath('provider-connections', id)}/options`),
  connectionImport: (id: string, texts: string[]) => json<Record<string, unknown>>(`${idPath('provider-connections', id)}/import`, { method: 'POST', body: body({ texts }) }),
  pluginTools: () => json<{ tools: { name: string; package: string; tool: string; description: string }[] }>('/mcp/tools'),
  insights: (window: InsightsWindowKey, signal?: AbortSignal) => json<Insights>(`/insights?window=${window}`, { signal }),
  /** The allowance trend and expiry outlook. A live snapshot: never cached. */
  allowances: (signal?: AbortSignal) => json<AllowanceOutlook>('/allowances', { signal }),
  routes: (signal?: AbortSignal) => json<ModelRoute[]>('/routes', { signal }),
  groups: (signal?: AbortSignal) => json<RouteGroup[]>('/groups', { signal }),
  modelCatalogue: (signal?: AbortSignal) => json<ModelCatalogue>('/model-catalogue', { signal }),
  foundGroups: (signal?: AbortSignal) => json<FoundGroups>('/groups/found', { signal }),
  setFoundGroups: (on: boolean, skip?: string[]) => json<FoundGroups>('/groups/found', { method: 'POST', body: body({ on, skip }) }),
  switchFoundGroup: (name: string, on: boolean) => json<FoundGroups>(`/groups/found/${encodeURIComponent(name)}/switch`, { method: 'POST', body: body({ on }) }),
  switchGroup: (name: string, on: boolean) => json<{ name: string; enabled: boolean }>(`/groups/${encodeURIComponent(name)}/switch`, { method: 'POST', body: body({ on }) }),
  orderGroups: (order: string[]) => json<{ order: string[] }>('/groups/order', { method: 'POST', body: body({ order }) }),
  shareGroup: (name: string) => json<SharedRouteGroup>(`/groups/${encodeURIComponent(name)}/share`),
  copyGroup: (name: string, target: string) => json<SharedRouteGroup>(`/groups/${encodeURIComponent(name)}/copy`, { method: 'POST', body: body({ name: target }) }),
  importGroup: (text: string, replace = false) => json<GroupImportResult>('/groups/import', { method: 'POST', body: body({ text, replace }) }),
  /** The order the gateway will actually use, with the reason each member stands where it does. */
  groupPlan: (name: string) => json<GroupPlan>(`/groups/${encodeURIComponent(name)}/plan`),
  strategies: () => json<StrategyListing>('/strategies'),
  packageOptions: (id: string) => json<PackageOptions>(`${idPath('market/packages', id)}/options`),
  savePackageOptions: (id: string, options: unknown) => json<PackageOptions>(`${idPath('market/packages', id)}/options`, { method: 'PUT', body: body({ options }) }),
  saveGroup: (input: { name: string; description?: string | null; strategy?: RouteStrategy; members: RouteGroupMember[]; patterns?: { pattern: string; weight: number }[]; nested?: { name: string; weight: number }[]; picked?: { source_id: string; model: string } | null; affinity?: GroupAffinity; accounts?: string[]; keys?: string[]; rules?: GroupRule[]; tiers?: RouteGroupTier[] }) =>
    json<RouteGroup>('/groups', { method: 'PUT', body: body(input) }),
  deleteGroup: (name: string) => json<void>(idPath('groups', name), { method: 'DELETE' }),
  saveRoute: (input: { alias: string; source_id: string; model: string }) => json<ModelRoute>('/routes', { method: 'PUT', body: body(input) }),
  /** Replace an alias's whole ordered chain. The first target becomes primary. */
  saveRouteChain: (input: { alias: string; targets: ModelRouteTarget[] }) => json<ModelRoute>('/routes', { method: 'PUT', body: body(input) }),
  deleteRoute: (alias: string) => json<void>(idPath('routes', alias), { method: 'DELETE' }),
};
