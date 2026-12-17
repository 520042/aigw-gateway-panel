// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { ConnectionAccountPanel } from '../src/pages/providers/ConnectionAccountPanel';
import { api, ApiError } from '../src/lib/api';
import type { InstalledPackage, Provider, ProviderConnection, SubscriptionAccount } from '../src/lib/types';

const connection = {
  id: 'pc_loomy', provider_id: 'loomy', display_name: 'magpie · loomy', site: null,
  implementation_kind: 'package', implementation_id: null,
  package_name: '@magpie-community/opencode-loomy-auth', package_version: '0.1.14',
  package_sha256: null, execution_fingerprint: null, base_url: null, allow_private: false,
  auth_kind: 'oauth', credential_ref: 'cred_loomy', capabilities: ['chat'],
  enabled: true, checkin_enabled: true, status: 'ready', last_error: null,
  revision: 1, created_at: 1, updated_at: 1,
} as ProviderConnection;

const installed = {
  id: 'pkg_loomy', package: '@magpie-community/opencode-loomy-auth', version: '0.1.14',
  active: true, status: 'enabled', manifest: { provider_ids: ['loomy'] }, files: [],
} as unknown as InstalledPackage;

const account: SubscriptionAccount = {
  id: 'sub_loomy', platform: 'loomy', name: 'Loomy account', status: 'active',
  expires_at: null, last_refresh_at: null, last_refresh_error: null,
  linked_sources: 0, linked_source_ids: [], created_at: 1, updated_at: 1,
};

function mount(target = connection, catalogue: Provider[] = []) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider>
    <ConnectionAccountPanel connection={target} packages={[installed]} catalogue={catalogue} onChanged={vi.fn()} />
  </PreferencesProvider></QueryClientProvider>);
}

function packageMethod(type: 'api' | 'oauth') {
  vi.spyOn(api, 'marketPackageDetail').mockResolvedValue({
    ...installed, readme: '', needs_node: false,
    auth_methods: [{ type, label: 'Loomy sign-in', provider_id: connection.provider_id }],
  });
}

afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('the account panel of a package connection', () => {
  it('shows why the package could not be read instead of claiming it has no sign-in method', async () => {
    vi.spyOn(api, 'marketPackageDetail').mockRejectedValue(new ApiError(500, 'PACKAGE_READ_FAILED'));
    mount();
    expect(await screen.findByText('PACKAGE_READ_FAILED')).toBeTruthy();
    expect(screen.queryByTestId(`connection-no-method-${connection.id}`)).toBeNull();
  });

  it('targets this connection for package OAuth and reports a failed binding after account save', async () => {
    packageMethod('oauth');
    const start = vi.spyOn(api, 'startPackageLogin').mockResolvedValue({ login_id: 'pl_1', url: '', instructions: '', method: 'auto' });
    vi.spyOn(api, 'pollPackageLogin').mockResolvedValue({ status: 'authorized', provider_id: 'loomy', account: {
      ...account,
      connection_sync: { connections: [
        { connection_id: 'pc_other', status: 'bound', model_sync: { status: 'synced', model_count: 3 } },
        { connection_id: connection.id, status: 'bind_failed' },
      ] },
    } });
    mount();
    fireEvent.click(await screen.findByTestId(`connection-signin-${connection.id}-0`));
    expect(await screen.findByText('账号已保存，但未能绑定到此连接。')).toBeTruthy();
    expect(start).toHaveBeenCalledExactlyOnceWith(installed.id, {
      provider_id: 'loomy', connection_id: connection.id, method_index: 0, inputs: {},
    });
    expect(screen.queryByText('账号已绑定到此连接。')).toBeNull();
    expect(screen.queryByText(/同步 3 个模型/)).toBeNull();
  });

  it.each([true, false])('uses the targeted binding result to report the package key save (bound=%s)', async bound => {
    packageMethod('api');
    const save = vi.spyOn(api, 'savePackageAccount').mockResolvedValue({ ...account, connection_sync: bound
      ? { connections: [{ connection_id: connection.id, status: 'bound' }] } : null });
    mount();
    fireEvent.click(await screen.findByTestId(`connection-signin-${connection.id}-0`));
    const form = screen.getByTestId('package-key-form');
    const fixtureKey = `fixture-${crypto.randomUUID()}`;
    fireEvent.change(within(form).getByTestId('package-key-input'), { target: { value: fixtureKey } });
    fireEvent.submit(form);
    expect(await screen.findByText(bound ? '密钥已保存，下一次请求生效。' : '账号已保存，但未能绑定到此连接。')).toBeTruthy();
    expect(save).toHaveBeenCalledExactlyOnceWith(installed.id, {
      provider_id: 'loomy', connection_id: connection.id, method_index: 0, inputs: {}, key: fixtureKey,
    });
  });

  it('targets the existing first-party connection', async () => {
    const provider: Provider = {
      id: 'fixture-provider', name: { default: 'Fixture' }, group: 'client', login: 'device',
      base_url: 'https://provider.example.invalid', plugin_id: 'fixture', models: [], note: null,
      methods: [{ id: 'device', kind: 'device', available: true }],
    };
    const target: ProviderConnection = { ...connection, provider_id: provider.id, implementation_kind: 'first_party' };
    const start = vi.spyOn(api, 'startPlatformLogin').mockResolvedValue({ login_id: 'l1', platform: provider.id, authorize_url: '' });
    vi.spyOn(api, 'pollPlatformLogin').mockResolvedValue({ status: 'authorized', account });
    mount(target, [provider]);
    fireEvent.click(screen.getByTestId(`connection-signin-${target.id}-device`));
    expect(await screen.findByText('账号已保存，但未能绑定到此连接。')).toBeTruthy();
    expect(start).toHaveBeenCalledExactlyOnceWith({
      platform: provider.id, name: target.display_name, method: 'device', inputs: {}, connection_id: target.id,
    });
  });
});
