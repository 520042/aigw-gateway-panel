import { adminToken, notifyAuthRequired } from './auth';
import type { AccessKey, Insights, ProbeModelsInput, ProbeModelsReport, RouteGroup, RouteGroupMember, InsightsWindowKey, DevicePoll, DeviceStart, DeviceStartInput, EndpointProbe, Health, KeyCreated, ModelRoute, ModelRouteTarget, PkceStart, PkceStartInput, AdjustmentRule, ProviderGroupCount, ProviderList, LoginPoll, LoginPlatform, LoginStart, PluginList, PresetPlatform, PresetStart, RequestRecord, Source, SourceInput, SourceTest, SubscriptionAccount, SubscriptionInput, SubscriptionRefreshOutcome, VerificationState, VerificationBatch, VerificationSettings } from './types';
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
      response.status === 401 ? 'authError' : 'httpError');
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
  plugins: (signal?: AbortSignal) => json<PluginList>('/plugins', { signal }),
  sources: (signal?: AbortSignal) => json<Source[]>('/sources', { signal }),
  saveSource: (input: SourceInput, id?: string) => json<Source>(id ? idPath('sources', id) : '/sources', { method: id ? 'PUT' : 'POST', body: body(input) }),
  /** Ask an unsaved endpoint what models it serves. Nothing is stored. */
  probeModels: (input: ProbeModelsInput) => json<ProbeModelsReport>('/sources/probe-models', { method: 'POST', body: body(input) }),
  deleteSource: (id: string) => json<void>(idPath('sources', id), { method: 'DELETE' }),
  syncSource: (id: string) => json<Source>(`${idPath('sources', id)}/sync`, { method: 'POST' }),
  probeSource: (id: string) => json<EndpointProbe>(`${idPath('sources', id)}/probe`, { method: 'POST' }),
  testSource: (id: string, model: string) => json<SourceTest>(`${idPath('sources', id)}/test`, { method: 'POST', body: body({ model }) }),
  verification: (id: string, signal?: AbortSignal) => json<VerificationState>(`${idPath('sources', id)}/verification`, { signal }),
  verifyModels: (id: string, models: string[]) => json<VerificationBatch | null>(`${idPath('sources', id)}/verification`, { method: 'POST', body: body({ models }) }),
  stopVerification: (id: string, batch_id?: string) => json<{ cancelled: number }>(`${idPath('sources', id)}/verification/stop`, { method: 'POST', body: body({ batch_id }) }),
  keys: (signal?: AbortSignal) => json<AccessKey[]>('/keys', { signal }),
  createKey: (label: string) => json<KeyCreated>('/keys', { method: 'POST', body: body({ label }) }),
  rotateKey: (id: string) => json<KeyCreated>(`${idPath('keys', id)}/rotate`, { method: 'POST' }),
  enableKey: (id: string, enabled: boolean) => json<AccessKey>(idPath('keys', id), { method: 'PATCH', body: body({ enabled }) }),
  deleteKey: (id: string) => json<void>(idPath('keys', id), { method: 'DELETE' }),
  subscriptions: (signal?: AbortSignal) => json<SubscriptionAccount[]>('/subscriptions', { signal }),
  createSubscription: (input: SubscriptionInput) => json<SubscriptionAccount>('/subscriptions', { method: 'POST', body: body(input) }),
  deleteSubscription: (id: string) => json<void>(idPath('subscriptions', id), { method: 'DELETE' }),
  refreshSubscription: (id: string) => json<{ outcome: SubscriptionRefreshOutcome; account: SubscriptionAccount }>(`${idPath('subscriptions', id)}/refresh`, { method: 'POST' }),
  /** A null account id unlinks everything; the array form sets an ordered pool. */
  linkSourceSubscription: (sourceId: string, accountIds: string[]) => json<Source>(`${idPath('sources', sourceId)}/subscription`, { method: 'PUT', body: body({ account_ids: accountIds }) }),
  requests: (signal?: AbortSignal) => json<RequestRecord[]>('/requests', { signal }),
  startPkceAuthorization: (input: PkceStartInput) => json<PkceStart>('/subscriptions/oauth/pkce', { method: 'POST', body: body(input) }),
  startDeviceAuthorization: (input: DeviceStartInput) => json<DeviceStart>('/subscriptions/oauth/device', { method: 'POST', body: body(input) }),
  pollDeviceAuthorization: (id: string) => json<DevicePoll>(`/subscriptions/oauth/device/${encodeURIComponent(id)}`),
  startPresetAuthorization: (input: { platform: PresetPlatform; name: string }) => json<PresetStart>('/subscriptions/oauth/preset', { method: 'POST', body: body(input) }),
  completePresetAuthorization: (input: { authorization_id: string; code: string }) => json<{ status: string }>('/subscriptions/oauth/preset/complete', { method: 'POST', body: body(input) }),
  // `login_id` / `password` are only used by a password platform; every other flow
  // ignores them, so one call shape serves all of them.
  startPlatformLogin: (input: { platform: LoginPlatform; name: string; login_id?: string; password?: string }) => json<LoginStart>('/subscriptions/login', { method: 'POST', body: body(input) }),
  pollPlatformLogin: (id: string) => json<LoginPoll>(`/subscriptions/login/${encodeURIComponent(id)}`),
  cancelPlatformLogin: (id: string) => json<void>(`/subscriptions/login/${encodeURIComponent(id)}`, { method: 'DELETE' }),
  sourceAdjustments: (id: string, signal?: AbortSignal) => json<{ adjustments: AdjustmentRule[] }>(`${idPath('sources', id)}/adjustments`, { signal }),
  providers: (signal?: AbortSignal) => json<ProviderList>('/providers', { signal }),
  providerGroups: (signal?: AbortSignal) => json<ProviderGroupCount[]>('/providers/groups', { signal }),
  insights: (window: InsightsWindowKey, signal?: AbortSignal) => json<Insights>(`/insights?window=${window}`, { signal }),
  routes: (signal?: AbortSignal) => json<ModelRoute[]>('/routes', { signal }),
  groups: (signal?: AbortSignal) => json<RouteGroup[]>('/groups', { signal }),
  saveGroup: (input: { name: string; description?: string | null; members: RouteGroupMember[] }) =>
    json<RouteGroup>('/groups', { method: 'PUT', body: body(input) }),
  deleteGroup: (name: string) => json<void>(idPath('groups', name), { method: 'DELETE' }),
  saveRoute: (input: { alias: string; source_id: string; model: string }) => json<ModelRoute>('/routes', { method: 'PUT', body: body(input) }),
  /** Replace an alias's whole ordered chain. The first target becomes primary. */
  saveRouteChain: (input: { alias: string; targets: ModelRouteTarget[] }) => json<ModelRoute>('/routes', { method: 'PUT', body: body(input) }),
  deleteRoute: (alias: string) => json<void>(idPath('routes', alias), { method: 'DELETE' }),
};
export function sourceInput(source: Source, enabled = source.enabled, verification?: VerificationSettings): SourceInput {
  return { name: source.name, base_url: source.base_url, auth_kind: source.auth_kind, plugin_id: source.plugin_id, enabled,
    allow_private: source.allow_private, models: source.models, clear_secret: false, ...(verification ? { verification } : {}) };
}
