// @vitest-environment jsdom
//
// The default "add connection" path.
//
// It used to be a seven-field engineering form: provider id, implementation id
// and base URL were already in the catalogue, so asking for them again was both
// busywork and a way for the two to disagree. These tests pin the replacement —
// the operator picks a platform and only supplies what a platform genuinely
// needs — plus the two escape hatches (advanced form, custom endpoint) and the
// per-connection switch that came with it.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { ProvidersPage } from '../src/pages/Providers';
import { api } from '../src/lib/api';
import type { Provider, ProviderConnection, SubscriptionAccount } from '../src/lib/types';

const connection = (overrides: Partial<ProviderConnection> = {}): ProviderConnection => ({
  id: 'pc_new', provider_id: 'river', display_name: 'River', site: null,
  implementation_kind: 'first_party', implementation_id: 'openai-compatible',
  package_name: null, package_version: null, package_sha256: null,
  execution_fingerprint: null, base_url: 'https://river.example/v1', allow_private: false,
  auth_kind: 'api_key', credential_ref: null,
  capabilities: ['chat', 'models', 'stream'], enabled: true, checkin_enabled: true,
  status: 'ready', last_error: null, revision: 1, created_at: 1, updated_at: 1,
  ...overrides,
});

const qoder: Provider = {
  id: 'apk-qoder', name: { default: 'Qoder' }, group: 'client', login: 'device',
  base_url: 'https://api1.qoder.sh', plugin_id: 'qoder',
  methods: [{ id: 'device', kind: 'device', available: true, label: { default: 'Sign in with Qoder' } }],
  models: ['qwen3-coder'], note: null,
};
const river: Provider = {
  id: 'river', name: { default: 'River' }, group: 'official', login: 'manual',
  base_url: 'https://river.example/v1', plugin_id: 'openai-compatible',
  methods: [{ id: 'key', kind: 'manual', available: true, label: { default: 'API key' } }],
  models: [], note: null,
};
const staticLane: Provider = {
  id: 'static-lane', name: { default: 'Static Lane' }, group: 'free', login: 'none',
  base_url: 'https://static.example', plugin_id: 'openai-compatible',
  static_models: true, models: ['s-one', 's-two'], note: null,
};

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider><ProvidersPage /></PreferencesProvider></QueryClientProvider>);
}

beforeEach(() => {
  vi.stubGlobal('fetch', vi.fn().mockRejectedValue(new Error('Unexpected fetch in test')));
  vi.spyOn(api, 'pluginActions').mockResolvedValue({ actions: [] });
  const values = new Map<string, string>();
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: { getItem: (k: string) => values.get(k) ?? null, setItem: (k: string, v: string) => { values.set(k, v); }, removeItem: (k: string) => { values.delete(k); }, clear: () => values.clear() },
  });
  vi.spyOn(window, 'confirm').mockReturnValue(true);
  vi.spyOn(api, 'providerConnections').mockResolvedValue([]);
  vi.spyOn(api, 'providerConnectionSummary').mockResolvedValue({ connections: [] });
  vi.spyOn(api, 'subscriptions').mockResolvedValue([]);
  vi.spyOn(api, 'providers').mockResolvedValue({ providers: [qoder, river, staticLane], skipped: [] });
  vi.spyOn(api, 'marketPackages').mockResolvedValue({ packages: [], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } });
  vi.spyOn(api, 'retirementPreview').mockResolvedValue({
    legacy_present: false,
    legacy: { sources: 0, enabled_sources: 0, source_models: 0, source_accounts: 0, source_account_models: 0, source_adjustments: 0, verification_batches: 0, aliases: 0, alias_legacy_targets: 0, group_legacy_members: 0, free_legacy_members: 0, requests: 0 },
    connections: { total: 0, enabled: 0, with_credential: 0, models: 0 },
    accounts: { total: 0, bound_to_connections: 0, bound_to_legacy_sources: 0 },
  });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

async function openPicker() {
  mount();
  fireEvent.click(await screen.findByTestId('provider-new'));
  return screen.findByTestId('add-connection-drawer');
}

describe('add connection drawer', () => {
  it('lists the catalogue and narrows it by name', async () => {
    const drawer = await openPicker();
    expect(await within(drawer).findByTestId('add-provider-river')).toBeTruthy();
    expect(within(drawer).getByTestId('add-provider-apk-qoder')).toBeTruthy();
    fireEvent.change(within(drawer).getByTestId('add-connection-search'), { target: { value: 'qoder' } });
    expect(within(drawer).queryByTestId('add-provider-river')).toBeNull();
    expect(within(drawer).getByTestId('add-provider-apk-qoder')).toBeTruthy();
  });

  it('derives every engineering field from the catalogue and only asks for the key', async () => {
    const create = vi.spyOn(api, 'createProviderConnection').mockResolvedValue(connection());
    vi.spyOn(api, 'syncProviderConnection').mockResolvedValue([{ model: 'm1' }] as never);
    const drawer = await openPicker();
    fireEvent.click(await within(drawer).findByTestId('add-provider-choose-river'));
    const setup = within(drawer).getByTestId('add-connection-setup');
    // Nothing to type but the credential: no provider id, implementation, or URL.
    expect(within(setup).queryByText('Provider ID')).toBeNull();
    expect(within(setup).queryByText('实现 ID')).toBeNull();
    fireEvent.change(within(setup).getByTestId('add-connection-key'), { target: { value: 'sk-test-runtime-generated' } });
    fireEvent.click(within(setup).getByTestId('add-connection-submit'));
    await waitFor(() => expect(create).toHaveBeenCalled());
    const input = create.mock.calls[0][0];
    expect(input.provider_id).toBe('river');
    expect(input.display_name).toBe('River');
    expect(input.implementation_kind).toBe('first_party');
    expect(input.implementation_id).toBe('openai-compatible');
    expect(input.base_url).toBe('https://river.example/v1');
    expect(input.auth_kind).toBe('api_key');
    expect(input.secret).toBe('sk-test-runtime-generated');
    expect(input.capabilities).toEqual(['chat', 'models', 'stream']);
    expect(input.enabled).toBe(true);
  });

  it('signs in without a connection target, then creates the connection with the returned account id', async () => {
    const create = vi.spyOn(api, 'createProviderConnection').mockResolvedValue(connection({
      provider_id: 'apk-qoder', display_name: 'Qoder', implementation_id: 'qoder',
      auth_kind: 'device', credential_ref: 'sub_qoder',
    }));
    const sync = vi.spyOn(api, 'syncProviderConnection').mockResolvedValue([]);
    const start = vi.spyOn(api, 'startPlatformLogin').mockResolvedValue({ login_id: 'l1', platform: 'apk-qoder', authorize_url: 'https://qoder.example/x' });
    vi.spyOn(api, 'pollPlatformLogin').mockResolvedValue({ status: 'authorized', account: {
      id: 'sub_qoder', platform: 'apk-qoder', name: 'Qoder', status: 'active',
      expires_at: null, last_refresh_at: null, last_refresh_error: null,
      linked_sources: 0, linked_source_ids: [], created_at: 1, updated_at: 1,
      connection_sync: null,
    } });
    const drawer = await openPicker();
    fireEvent.click(await within(drawer).findByTestId('add-provider-choose-apk-qoder'));
    fireEvent.click(within(drawer).getByTestId('add-connection-login-device'));
    await screen.findByText('已授权，账号已创建。');
    expect(start).toHaveBeenCalledWith({ platform: 'apk-qoder', method: 'device', name: 'Qoder', inputs: {} });
    expect(start.mock.calls[0][0]).not.toHaveProperty('connection_id');
    expect(create).not.toHaveBeenCalled();
    expect(screen.queryByTestId('add-connection-drawer')).toBeNull();
    fireEvent.click(screen.getByTestId('login-cancel'));
    await waitFor(() => expect(create).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
      provider_id: 'apk-qoder', implementation_kind: 'first_party', auth_kind: 'device', credential_ref: 'sub_qoder',
    })));
    await waitFor(() => expect(sync).toHaveBeenCalledExactlyOnceWith('pc_new'));
  });

  it('custom endpoint asks for protocol, endpoint, key and an optional model list', async () => {
    const create = vi.spyOn(api, 'createProviderConnection').mockResolvedValue(connection({
      provider_id: 'api-example-com', display_name: 'api.example.com', base_url: 'https://api.example.com/v1',
    }));
    const sync = vi.spyOn(api, 'syncProviderConnection').mockResolvedValue([] as never);
    const drawer = await openPicker();
    fireEvent.click(await within(drawer).findByTestId('add-connection-custom'));
    const form = within(drawer).getByTestId('add-connection-custom-form');
    expect(form.querySelectorAll('input')).toHaveLength(3);
    expect(within(form).getByTestId('add-custom-protocol-openai')).toBeTruthy();
    expect(within(form).getByTestId('add-custom-protocol-anthropic')).toBeTruthy();
    expect(within(form).queryByLabelText('连接名称')).toBeNull();
    expect(within(form).queryByLabelText('实现 ID')).toBeNull();
    expect(within(form).queryByRole('checkbox')).toBeNull();
    fireEvent.change(within(form).getByTestId('add-custom-endpoint'), { target: { value: 'https://api.example.com/v1/' } });
    fireEvent.change(within(form).getByTestId('add-custom-key'), { target: { value: 'sk-test-runtime-generated' } });
    fireEvent.change(within(form).getByTestId('add-custom-models'), {
      target: { value: 'model-a, model-b  model-b' },
    });
    fireEvent.click(within(form).getByTestId('add-custom-submit'));
    await waitFor(() => expect(create).toHaveBeenCalled());
    const input = create.mock.calls[0][0];
    expect(input.provider_id).toBe('api.example.com');
    expect(input.display_name).toBe('api.example.com');
    expect(input.base_url).toBe('https://api.example.com/v1');
    expect(input.implementation_id).toBe('openai-compatible');
    expect(input.capabilities).toEqual(['chat', 'models', 'stream', 'tools']);
    // The declared list is the catalogue: a vendor without /models is not asked.
    expect(input.models).toEqual(['model-a', 'model-b']);
    expect(sync).not.toHaveBeenCalled();
  });

  it('skips the model pull for a platform that only has a static catalogue', async () => {
    const create = vi.spyOn(api, 'createProviderConnection').mockResolvedValue(connection({
      provider_id: 'static-lane', display_name: 'Static Lane', status: 'ready',
    }));
    const sync = vi.spyOn(api, 'syncProviderConnection').mockResolvedValue([] as never);
    const drawer = await openPicker();
    fireEvent.click(await within(drawer).findByTestId('add-provider-choose-static-lane'));
    fireEvent.click(within(drawer).getByTestId('add-connection-submit'));
    await waitFor(() => expect(create).toHaveBeenCalled());
    expect(await screen.findByText(/静态目录 2 个模型/)).toBeTruthy();
    expect(sync).not.toHaveBeenCalled();
  });
});

describe('connection card', () => {
  it('offers automatic check-in only where the capability exists', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([
      connection({ id: 'pc_ci', capabilities: ['chat', 'checkin'] }),
      connection({ id: 'pc_plain', capabilities: ['chat'] }),
    ]);
    const update = vi.spyOn(api, 'updateProviderConnection').mockResolvedValue(connection({ id: 'pc_ci', capabilities: ['chat', 'checkin'], checkin_enabled: false }));
    mount();
    fireEvent.click(await screen.findByTestId('connection-open-pc_ci'));
    fireEvent.click(await screen.findByTestId('connection-tab-advanced-pc_ci'));
    const toggle = within(screen.getByTestId('connection-detail')).getByTestId('connection-checkin-pc_ci') as HTMLInputElement;
    expect(toggle.checked).toBe(true);
    fireEvent.click(toggle);
    await waitFor(() => expect(update).toHaveBeenCalledWith('pc_ci', { checkin_enabled: false }));
    expect(screen.queryByTestId('connection-checkin-pc_plain')).toBeNull();
  });

  it('names the account bound to a connection', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([connection({ credential_ref: 'sub_river' })]);
    const account: SubscriptionAccount = {
      id: 'sub_river', platform: 'claude_code', name: 'river-main', status: 'active',
      expires_at: null, last_refresh_at: null, last_refresh_error: null,
      linked_sources: 1, linked_source_ids: ['pc_new'], created_at: 1, updated_at: 1,
    };
    vi.mocked(api.subscriptions).mockResolvedValue([account]);
    mount();
    const label = await screen.findByTestId('connection-account-pc_new');
    expect(label.textContent).toContain('river-main');
    expect(label.textContent).toContain('账号有效');
  });
});
