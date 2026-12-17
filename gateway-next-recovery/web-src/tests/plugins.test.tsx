// @vitest-environment jsdom
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { PluginsPage } from '../src/pages/Plugins';
import { api } from '../src/lib/api';
import type { InstalledPackage } from '../src/lib/types';

const installed = (overrides: Partial<InstalledPackage> = {}): InstalledPackage => ({
  id: 'pkg_a', package: '@magpie-community/opencode-river-auth', version: '0.1.1',
  integrity: 'sha512-a', sha256: 'a'.repeat(64), size_bytes: 1, installed_at: 1,
  active: false, disabled_at: null, status: 'installed',
  manifest: { name: '@magpie-community/opencode-river-auth', version: '0.1.1', kind: 'provider', provider_ids: ['river'], has_install_scripts: false, os: null, cpu: null },
  files: [], runnable: false, blocked_reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED', ...overrides,
});

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider><PluginsPage /></PreferencesProvider></QueryClientProvider>);
}

/** Expand the card's login disclosure and return the card. */
async function openSignIn(): Promise<HTMLElement> {
  fireEvent.click(await screen.findByTestId('plugin-login-toggle-pkg_a'));
  return screen.findByTestId('plugin-pkg_a');
}

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function () { this.setAttribute('open', ''); };
  HTMLDialogElement.prototype.close = function () { this.removeAttribute('open'); };
});
beforeEach(() => {
  vi.stubGlobal('fetch', vi.fn().mockRejectedValue(new Error('Unexpected fetch in test')));
  const values = new Map<string, string>();
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: { getItem: (k: string) => values.get(k) ?? null, setItem: (k: string, v: string) => { values.set(k, v); }, removeItem: (k: string) => { values.delete(k); }, clear: () => values.clear() },
  });
  vi.spyOn(api, 'marketPackages').mockResolvedValue({ packages: [], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } });
  vi.spyOn(api, 'market').mockResolvedValue({ configured: true, source_url: null, entries: [], fetched_at: null, stale: false, never_fetched: true } as never);
  vi.spyOn(api, 'packageUpdates').mockResolvedValue({ packages: [] });
  vi.spyOn(api, 'marketStats').mockResolvedValue({ available: false, fetched_at: null, packages: {} });
  vi.spyOn(api, 'providers').mockResolvedValue({ providers: [], skipped: [] });
  vi.spyOn(api, 'providerConnections').mockResolvedValue([]);
  vi.spyOn(api, 'marketPackageDetail').mockResolvedValue({ ...installed(), readme: '', auth_methods: [], needs_node: false } as never);
  vi.spyOn(window, 'confirm').mockReturnValue(true);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

describe('plugins workspace', () => {
  it('shows installed packages separately from the market action', async () => {
    vi.mocked(api.marketPackages).mockResolvedValue({ packages: [installed()], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } });
    mount();
    expect(await screen.findByTestId('plugin-pkg_a')).toBeTruthy();
    expect(screen.getByTestId('plugin-pkg_a').textContent).toContain('@magpie-community/opencode-river-auth');
    expect(screen.getByTestId('plugins-market')).toBeTruthy();
  });

  it('states what a package has actually done, and its last error', async () => {
    vi.mocked(api.marketPackages).mockResolvedValue({
      packages: [installed({
        id: 'pkg_hooks',
        status: 'enabled',
        active: true,
        activity: {
          requests: 12, request_failures: 2, responses: 10, signins: 1,
          strategies: 0, strategy_failures: 0, middleware: 3, middleware_failures: 0, middleware_events: 120, middleware_event_failures: 0, average_ms: 4,
          last_error: 'HOOK_CHAIN_TIMEOUT', last_at: 1,
        },
      })],
      runtime: { supported: true, reason: null },
    });
    vi.mocked(api.marketPackageDetail).mockResolvedValue({
      ...installed({ id: 'pkg_hooks', status: 'enabled', active: true, activity: {
        requests: 12, request_failures: 2, responses: 10, signins: 1,
        strategies: 0, strategy_failures: 0, middleware: 3, middleware_failures: 0,
        middleware_events: 120, middleware_event_failures: 0, average_ms: 4,
        last_error: 'HOOK_CHAIN_TIMEOUT', last_at: 1,
      } }), readme: '', auth_methods: [], needs_node: false,
    } as never);
    mount();
    fireEvent.click(await screen.findByTestId('plugin-open-pkg_hooks'));
    const line = await screen.findByTestId('package-activity-pkg_hooks');
    expect(line.textContent).toContain('钩子 12 次（2 失败）');
    expect(line.textContent).toContain('平均 4 ms');
    expect(line.textContent).toContain('完成通知 10 次');
    expect(line.textContent).toContain('中间件 3 次');
    expect(line.textContent).toContain('最后错误 HOOK_CHAIN_TIMEOUT');
    // Counters describe this process, and the row says so instead of implying
    // lifetime totals.
    expect(line.getAttribute('title')).toBe('自本次启动以来');
  });

  it('shows no activity line for a package that has run nothing', async () => {
    vi.mocked(api.marketPackages).mockResolvedValue({ packages: [installed()], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } });
    mount();
    await screen.findByTestId('plugin-pkg_a');
    expect(screen.queryByTestId('package-activity-pkg_a')).toBeNull();
  });

  it('switches to Discover and, with no catalogue yet, offers a fetch instead of an empty list', async () => {
    mount();
    fireEvent.click(await screen.findByTestId('plugins-market'));
    await waitFor(() => expect(screen.getByTestId('plugins-tab-discover').getAttribute('aria-selected')).toBe('true'));
    // No cached catalogue: a search box and "0 plugins" would both be lies.
    expect(screen.getByTestId('discover-no-catalogue')).toBeTruthy();
    expect(screen.queryByTestId('discover-search')).toBeNull();
    expect(screen.queryByTestId('discover-empty')).toBeNull();
  });

  it('opens the installed list without fetching any package detail', async () => {
    vi.mocked(api.marketPackages).mockResolvedValue({ packages: [installed({ status: 'enabled', active: true })], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } });
    mount();
    await screen.findByTestId('plugin-pkg_a');
    // The detail endpoint enumerates the package factory. A list of 48 packages
    // must not pay that cost before the operator asks for one.
    expect(api.marketPackageDetail).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId('plugin-login-toggle-pkg_a'));
    await waitFor(() => expect(api.marketPackageDetail).toHaveBeenCalledWith('pkg_a'));
  });

  it('states plainly when no package is installed', async () => {
    mount();
    expect(await screen.findByText('还没有已安装的包。')).toBeTruthy();
  });

  it('row carries enable and delete on the right, and opens a README detail', async () => {
    vi.mocked(api.marketPackages).mockResolvedValue({ packages: [installed({ status: 'enabled', active: true })], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } });
    const enable = vi.spyOn(api, 'disableMarketPackage').mockResolvedValue(installed({ status: 'disabled' }));
    const remove = vi.spyOn(api, 'removeMarketPackage').mockResolvedValue(undefined);
    vi.spyOn(api, 'marketPackageDetail').mockResolvedValue({ ...installed(), readme: '# River\n\nSign in with your account.', auth_methods: [], needs_node: false });
    mount();
    await screen.findByTestId('plugin-pkg_a');
    // Right-side actions exist.
    expect(screen.getByTestId('plugin-toggle-pkg_a')).toBeTruthy();
    expect(screen.getByTestId('plugin-delete-pkg_a')).toBeTruthy();
    // Clicking the row opens the detail drawer with the README.
    fireEvent.click(screen.getByTestId('plugin-open-pkg_a'));
    expect(await screen.findByTestId('plugin-detail')).toBeTruthy();
    expect(await screen.findByText(/Sign in with your account/)).toBeTruthy();
    // Enable/disable and delete call the API.
    fireEvent.click(screen.getByTestId('plugin-toggle-pkg_a'));
    await waitFor(() => expect(enable).toHaveBeenCalledWith('pkg_a'));
    fireEvent.click(screen.getByTestId('plugin-delete-pkg_a'));
    fireEvent.click(await screen.findByTestId('confirm-ok'));
    await waitFor(() => expect(remove).toHaveBeenCalledWith('pkg_a'));
  });

  it('does not offer sign-in for a tools package with no account', async () => {
    const tools = installed({
      active: true, status: 'enabled',
      manifest: {
        name: '@magpie-community/opencode-river-auth', version: '0.1.1', kind: 'tools',
        provider_ids: [], has_install_scripts: false, os: null, cpu: null,
      },
    });
    vi.mocked(api.marketPackages).mockResolvedValue({
      packages: [tools], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' },
    });
    mount();
    expect(await screen.findByTestId('plugin-pkg_a')).toBeTruthy();
    // "Sign in" opened a panel that only said there was no login method.
    expect(screen.queryByTestId('plugin-login-toggle-pkg_a')).toBeNull();
    expect(screen.getByText('无需登录')).toBeTruthy();
  });

  it('removes every kept version when the plugin is deleted', async () => {
    const older = installed({ id: 'pkg_old', version: '0.1.0', active: false, status: 'installed' });
    const current = installed({ id: 'pkg_new', version: '0.1.1', active: true, status: 'enabled' });
    vi.mocked(api.marketPackages).mockResolvedValue({
      packages: [older, current], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' },
    });
    const remove = vi.spyOn(api, 'removeMarketPackage').mockResolvedValue(undefined);
    mount();
    expect(await screen.findByTestId('plugin-pkg_new')).toBeTruthy();
    // One card is one plugin; deleting it must not leave the rollback copies
    // behind (the confirmation says the stored package is removed).
    fireEvent.click(screen.getByTestId('plugin-delete-pkg_new'));
    fireEvent.click(await screen.findByTestId('confirm-ok'));
    await waitFor(() => expect(remove).toHaveBeenCalledTimes(2));
    expect(remove.mock.calls.map(call => call[0]).sort()).toEqual(['pkg_new', 'pkg_old']);
  });

  it('lists a Node-only package\'s declared sign-in methods with an honest runtime note', async () => {
    vi.mocked(api.marketPackages).mockResolvedValue({ packages: [installed({ status: 'enabled', active: true })], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } });
    vi.spyOn(api, 'marketPackageDetail').mockResolvedValue({
      ...installed(), readme: '', needs_node: true,
      auth_methods: [{ type: 'oauth', label: 'Agnes browser sign-in (plan key)' }, { type: 'api', label: 'Agnes API key' }],
    });
    mount();
    fireEvent.click(await screen.findByTestId('plugin-open-pkg_a'));
    expect(await screen.findByText('登录方式')).toBeTruthy();
    expect(screen.getByText('Agnes browser sign-in (plan key)')).toBeTruthy();
    expect(screen.getByText('Agnes API key')).toBeTruthy();
    // The runtime limitation is stated once, not hidden.
    expect(screen.getByText(/QuickJS 无法执行它/)).toBeTruthy();
  });

  it('offers every sign-in of every provider a multi-provider package serves', async () => {
    // opencode-qoder-auth ships five providers; each is a separate subscription
    // with its own login. Showing only the first match was the reported bug.
    const pkg = installed({
      status: 'enabled', active: true,
      manifest: { ...installed().manifest, provider_ids: ['apk-qoder', 'qoder-cn', 'qoder-team'] },
    });
    vi.mocked(api.marketPackages).mockResolvedValue({ packages: [pkg], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } });
    vi.mocked(api.providers).mockResolvedValue({
      providers: [
        { id: 'apk-qoder', name: { default: 'Qoder' }, group: 'client', login: 'device', base_url: 'https://api1.qoder.sh', plugin_id: 'qoder', methods: [
          { id: 'device', kind: 'device', available: true, label: { default: 'Sign in with Qoder', translations: { 'zh-CN': '使用 Qoder 登录' } } },
          { id: 'pat', kind: 'password', available: true, label: { default: 'PAT', translations: { 'zh-CN': '使用 Qoder PAT 登录' } } },
        ] },
        { id: 'qoder-cn', name: { default: 'Qoder CN' }, group: 'client', login: 'device', base_url: 'https://gateway.qoder.com.cn', plugin_id: 'qoder', methods: [
          { id: 'device', kind: 'device', available: true, label: { default: 'CN', translations: { 'zh-CN': '使用 Qoder CN 登录' } } },
          { id: 'vpc', kind: 'device', available: true, label: { default: 'VPC', translations: { 'zh-CN': '使用 Qoder CN 企业版（VPC 实例）登录' } } },
        ] },
        { id: 'qoder-team', name: { default: 'Teams' }, group: 'client', login: 'device', base_url: 'https://gateway.qoder.com.cn', plugin_id: 'qoder', methods: [
          { id: 'device', kind: 'device', available: true, label: { default: 'Teams', translations: { 'zh-CN': '使用 Qoder Teams 登录' } } },
        ] },
      ], skipped: [],
    });
    mount();
    await screen.findByTestId('plugin-pkg_a');
    // One action opens a sheet with every provider × method, all the same width.
    const sheet = await openSignIn();
    for (const label of [
      '使用 Qoder 登录', '使用 Qoder PAT 登录', '使用 Qoder CN 登录',
      '使用 Qoder CN 企业版（VPC 实例）登录', '使用 Qoder Teams 登录',
    ]) {
      expect(within(sheet).getByText(label)).toBeTruthy();
    }
  });

  it('maps the package\'s own provider ids to the catalogue ids (qoder→apk-qoder)', async () => {
    // opencode-qoder-auth declares `qoder`/`qwenwork`, but the catalogue carries
    // `apk-qoder`/`apk-qwenwork`. Without the alias those two providers' logins
    // would silently vanish from the row.
    const pkg = installed({
      package: '@magpie-community/opencode-qoder-auth', status: 'enabled', active: true,
      manifest: { ...installed().manifest, name: '@magpie-community/opencode-qoder-auth', provider_ids: ['qoder', 'qwenwork'] },
    });
    vi.mocked(api.marketPackages).mockResolvedValue({ packages: [pkg], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } });
    vi.mocked(api.providers).mockResolvedValue({
      providers: [
        { id: 'apk-qoder', name: { default: 'Qoder' }, group: 'client', login: 'device', base_url: 'https://api1.qoder.sh', plugin_id: 'qoder', methods: [
          { id: 'device', kind: 'device', available: true, label: { default: 'Qoder' } },
        ] },
        { id: 'apk-qwenwork', name: { default: 'QwenWork' }, group: 'client', login: 'device', base_url: 'https://gateway.qwenwork.cn', plugin_id: 'qoder', methods: [
          { id: 'device', kind: 'device', available: true, label: { default: 'QwenWork' } },
        ] },
      ], skipped: [],
    });
    mount();
    await screen.findByTestId('plugin-pkg_a');
    const sheet = await openSignIn();
    expect(within(sheet).getByText('Qoder')).toBeTruthy();
    expect(within(sheet).getByText('QwenWork')).toBeTruthy();
  });

  it('shows every runtime-enumerated provider, including one the registry never listed', async () => {    // magpie reads the live factories, so qoder-team appears even though the
    // registry's provider list omits it. The runtime enumeration is the source
    // of truth for the buttons, not the registry metadata.
    const pkg = installed({
      package: '@magpie-community/opencode-qoder-auth', status: 'enabled', active: true,
      manifest: { ...installed().manifest, name: '@magpie-community/opencode-qoder-auth', provider_ids: ['qoder', 'qoder-cn', 'qwenwork', 'qwenwork-enterprise'] },
    });
    vi.mocked(api.marketPackages).mockResolvedValue({ packages: [pkg], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } });
    vi.mocked(api.providers).mockResolvedValue({
      providers: [
        { id: 'qoder-team', name: { default: 'Teams' }, group: 'client', login: 'device', base_url: 'https://gateway.qoder.com.cn', plugin_id: 'qoder', methods: [
          { id: 'device', kind: 'device', available: true, label: { default: 'Teams', translations: { 'zh-CN': '使用 Qoder Teams 登录' } } },
          { id: 'pat', kind: 'password', available: true, label: { default: 'Teams PAT' } },
        ] },
      ], skipped: [],
    });
    vi.mocked(api.marketPackageDetail).mockResolvedValue({
      ...pkg, readme: '', needs_node: true, methods_source: 'runtime', auth_methods: [],
      providers_runtime: [
        { id: 'qoder-team', name: 'Qoder Teams', export: 'QoderTeamAuthPlugin', methods: [
          { type: 'oauth', label: 'Sign in with Qoder Teams' },
          { type: 'oauth', label: 'Sign in with Qoder Teams PAT', prompts: [{ key: 'pat', kind: 'password', message: 'PAT', placeholder: 'pt-' }] },
        ] },
      ],
    } as never);
    mount();
    await screen.findByTestId('plugin-pkg_a');
    await screen.findByTestId('plugin-login-toggle-pkg_a');
    const sheet = await openSignIn();
    expect(within(sheet).getByText('Sign in with Qoder Teams')).toBeTruthy();
    expect(within(sheet).getByText('Sign in with Qoder Teams PAT')).toBeTruthy();
  });

  it('opens a package-owned API-key sign-in when the catalogue has no match', async () => {
    // river/agnes/zcode declare their own provider ids; the catalogue carries
    // different ids and only manual login. Their buttons used to be disabled
    // with "no implementation" — but the package itself is the implementation.
    const pkg = installed({
      status: 'enabled', active: true,
      manifest: { ...installed().manifest, provider_ids: ['river'] },
    });
    vi.mocked(api.marketPackages).mockResolvedValue({ packages: [pkg], runtime: { supported: true, reason: '' } });
    vi.mocked(api.marketPackageDetail).mockResolvedValue({
      ...pkg, readme: '', needs_node: true, methods_source: 'runtime', auth_methods: [],
      providers_runtime: [
        { id: 'river', name: 'River', export: 'RiverAuthPlugin', methods: [
          { type: 'api', label: 'River API key', placeholder: 'rv_…' },
        ] },
      ],
    } as never);
    const save = vi.spyOn(api, 'savePackageAccount').mockResolvedValue({
      id: 'sub_river', platform: 'river', name: 'River account', status: 'active',
      expires_at: null, last_refresh_at: null, last_refresh_error: null,
      linked_sources: 0, linked_source_ids: [], created_at: 1, updated_at: 1,
    });
    mount();
    await screen.findByTestId('plugin-pkg_a');
    // Collapsed by default: no method is in the DOM until the third row opens.
    expect(screen.queryByText('River API key')).toBeNull();
    const sheet = await openSignIn();
    const button = within(sheet).getByRole('button', { name: /River API key/ });
    expect(screen.queryByTestId('login-methods-sheet')).toBeNull();
    expect(button.hasAttribute('disabled')).toBe(false);
    fireEvent.click(button);
    // An API-key method has no flow window: the form is inline in the card.
    expect(await screen.findByTestId('package-key-form')).toBeTruthy();
    expect(screen.getByTestId('package-key-input')).toBeTruthy();
    expect(screen.queryByTestId('package-login-drawer')).toBeNull();
    const fixtureKey = `fixture-${crypto.randomUUID()}`;
    fireEvent.change(screen.getByTestId('package-key-input'), { target: { value: fixtureKey } });
    fireEvent.submit(screen.getByTestId('package-key-form'));
    await waitFor(() => expect(save).toHaveBeenCalledExactlyOnceWith('pkg_a', {
      provider_id: 'river', method_index: 0, key: fixtureKey, inputs: {},
    }));
    expect(save.mock.calls[0][1]).not.toHaveProperty('connection_id');
  });

  it('falls back to statically declared methods when runtime enumeration cannot run', async () => {
    // Doubao Work's factory looks up the desktop app, which enumeration must not
    // do; its runtime list is empty, but the package still declares a method.
    const pkg = installed({
      status: 'enabled', active: true,
      manifest: { ...installed().manifest, provider_ids: ['doubao-work'] },
    });
    vi.mocked(api.marketPackages).mockResolvedValue({ packages: [pkg], runtime: { supported: true, reason: '' } });
    vi.mocked(api.marketPackageDetail).mockResolvedValue({
      ...pkg, readme: '', needs_node: true, methods_source: 'static',
      auth_methods: [{ type: 'oauth', label: '在豆包窗口中登录' }],
      providers_runtime: [],
    } as never);
    const start = vi.spyOn(api, 'startPackageLogin').mockResolvedValue({
      login_id: 'pl_doubao', url: '', instructions: '', method: 'auto',
    });
    vi.spyOn(api, 'pollPackageLogin').mockResolvedValue({ status: 'authorized', provider_id: 'doubao-work', account: {
      id: 'sub_doubao', platform: 'doubao-work', name: 'Fixture', status: 'active',
      expires_at: null, last_refresh_at: null, last_refresh_error: null,
      linked_sources: 0, linked_source_ids: [], created_at: 1, updated_at: 1,
    } });
    mount();
    const sheet = await openSignIn();
    fireEvent.click(within(sheet).getByRole('button', { name: /在豆包窗口中登录/ }));
    expect(await screen.findByText('未选择连接；账号已保存，但未绑定。')).toBeTruthy();
    expect(start).toHaveBeenCalledExactlyOnceWith('pkg_a', { provider_id: 'doubao-work', method_index: 0, inputs: {} });
    expect(start.mock.calls[0][1]).not.toHaveProperty('connection_id');
  });

  it('asks for an oauth method\'s prompts before starting the package sign-in', async () => {
    // zcode's team sign-in picks a site first; starting without it sends the
    // package an empty input and the wrong tenant.
    const pkg = installed({
      status: 'enabled', active: true,
      manifest: { ...installed().manifest, provider_ids: ['zcode'] },
    });
    vi.mocked(api.marketPackages).mockResolvedValue({ packages: [pkg], runtime: { supported: true, reason: '' } });
    vi.mocked(api.marketPackageDetail).mockResolvedValue({
      ...pkg, readme: '', needs_node: true, methods_source: 'runtime', auth_methods: [],
      providers_runtime: [
        { id: 'zcode', name: 'ZCode', export: 'ZCodeAuthPlugin', methods: [
          { type: 'oauth', label: 'Team plan', prompts: [
            { key: 'site', kind: 'text', message: 'Team site', placeholder: 'z.ai' },
          ] },
        ] },
      ],
    } as never);
    const start = vi.spyOn(api, 'startPackageLogin').mockResolvedValue({
      login_id: 'pl_1', url: 'https://login.example.invalid', instructions: '', method: 'auto',
    });
    mount();
    const sheet = await openSignIn();
    fireEvent.click(within(sheet).getByRole('button', { name: /Team plan/ }));
    expect(await screen.findByTestId('package-login-prompts')).toBeTruthy();
    expect(screen.getByLabelText('Team site')).toBeTruthy();
    expect(start).not.toHaveBeenCalled();
  });

  it('asks for a pasted code when the package flow says code', async () => {
    const pkg = installed({
      status: 'enabled', active: true,
      manifest: { ...installed().manifest, provider_ids: ['zcode'] },
    });
    vi.mocked(api.marketPackages).mockResolvedValue({ packages: [pkg], runtime: { supported: true, reason: '' } });
    vi.mocked(api.marketPackageDetail).mockResolvedValue({
      ...pkg, readme: '', needs_node: true, methods_source: 'runtime', auth_methods: [],
      providers_runtime: [
        { id: 'zcode', name: 'ZCode', export: 'ZCodeAuthPlugin', methods: [
          { type: 'oauth', label: 'Code sign-in' },
        ] },
      ],
    } as never);
    vi.spyOn(api, 'startPackageLogin').mockResolvedValue({
      login_id: 'pl_code', url: 'https://login.example.invalid/code',
      instructions: 'Paste it', method: 'code',
    });
    mount();
    const sheet = await openSignIn();
    fireEvent.click(within(sheet).getByRole('button', { name: /Code sign-in/ }));
    expect(await screen.findByTestId('package-login-code')).toBeTruthy();
    expect(screen.getByText('授权码')).toBeTruthy();
  });
});