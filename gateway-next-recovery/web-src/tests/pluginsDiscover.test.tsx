// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { PluginsPage } from '../src/pages/Plugins';
import { api, ApiError } from '../src/lib/api';
import type { InstalledPackage, MarketEntry, MarketState, MarketStats } from '../src/lib/types';

const PACKAGE = '@magpie-community/opencode-demo-auth';

function entry(overrides: Partial<MarketEntry> = {}): MarketEntry {
  return {
    package: PACKAGE, name: 'Demo Source', category: 'provider', providers: ['apk-qoder'],
    known_provider_ids: ['apk-qoder'], summary: { en: 'A source plugin', zh: '一个接入源插件' },
    icon: null, community: true, replaces: null, supported: true, runnable: false,
    blocked_reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED', ...overrides,
  };
}

const market: MarketState = {
  configured: true, source_url: 'https://example.invalid/registry.json',
  fetched_at: Date.now(), stale: false, never_fetched: false,
  entries: [
    entry(),
    entry({ package: '@magpie-community/agent-demo', name: 'Agent Demo', category: 'agent', providers: [], known_provider_ids: [], replaces: ['builtin-agent'] }),
    entry({ package: '@magpie-community/gateway-middleware', name: 'Middleware', category: 'middleware', providers: [], known_provider_ids: [] }),
  ],
};

const stats: MarketStats = {
  available: true, fetched_at: Date.now(),
  packages: {
    [PACKAGE]: { weekly_downloads: 12345, monthly_downloads: 50000, version: '0.2.74', publisher: 'yetone', repository: null, updated: null },
  },
};

function installed(overrides: Partial<InstalledPackage> = {}): InstalledPackage {
  return {
    id: 'pkg_a', package: PACKAGE, version: '0.2.70', integrity: 'sha512-a', sha256: 'a'.repeat(64),
    size_bytes: 1, installed_at: Date.now(), active: true, disabled_at: null, status: 'enabled',
    manifest: { name: PACKAGE, version: '0.2.70', kind: 'provider', provider_ids: ['apk-qoder'], has_install_scripts: false, os: null, cpu: null },
    files: [], runnable: false, blocked_reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED', ...overrides,
  };
}

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider><PluginsPage /></PreferencesProvider></QueryClientProvider>);
}

beforeEach(() => {
  const values = new Map<string, string>();
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: { getItem: (k: string) => values.get(k) ?? null, setItem: (k: string, v: string) => { values.set(k, v); }, removeItem: (k: string) => { values.delete(k); }, clear: () => values.clear() },
  });
  vi.spyOn(window, 'confirm').mockReturnValue(true);
  vi.spyOn(api, 'market').mockResolvedValue(market);
  vi.spyOn(api, 'refreshMarket').mockResolvedValue(market);
  vi.spyOn(api, 'marketMirror').mockResolvedValue({ on: false, npm_registry: 'https://registry.npmjs.org', dist_base: 'https://raw.githubusercontent.com/x/', source: 'primary' });
  vi.spyOn(api, 'setMarketMirror').mockImplementation(async (on: boolean) => ({ on, npm_registry: on ? 'https://registry.npmmirror.com' : 'https://registry.npmjs.org', dist_base: 'https://cdn.jsdelivr.net/x/', source: on ? 'mirror' as const : 'primary' as const }));
  vi.spyOn(api, 'marketStats').mockResolvedValue(stats);
  vi.spyOn(api, 'marketPackages').mockResolvedValue({ packages: [], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } });
  vi.spyOn(api, 'packageUpdates').mockResolvedValue({ packages: [] });
  vi.spyOn(api, 'marketPackageLatest').mockResolvedValue({ package: 'unlisted-plugin', version: '1.0.0', source: 'npm' });
  vi.spyOn(api, 'marketTagged').mockResolvedValue({ available: true, generated: null, fetched_at: 1, plugins: [
    { spec: 'github:owner/tagged', package: 'tagged-pkg', repo: 'owner/tagged', owner: 'owner', stars: 99, pushed: null, license: 'MIT', description: 'Tagged description', kind: 'provider', icon: null },
  ] });
  vi.spyOn(api, 'providers').mockResolvedValue({ providers: [], skipped: [] });
  vi.spyOn(api, 'providerConnections').mockResolvedValue([]);
  vi.spyOn(api, 'marketPackageDetail').mockResolvedValue({ ...installed(), readme: '', auth_methods: [], needs_node: false } as never);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('plugins discover', () => {
  it('puts tagged repositories on the kind shelf, not in a section of their own', async () => {
    mount();
    fireEvent.click(await screen.findByTestId('plugins-market'));
    // The reference project does not give tagged repositories a section of their
    // own: a repository's declared kind puts it on the same Provider shelf as the
    // curated catalogue. A separate "GitHub tags" shelf reads as a different kind
    // of thing, which it is not.
    const providerShelf = await screen.findByTestId('discover-shelf-provider');
    expect(within(providerShelf).getByTestId('tagged-github:owner/tagged')).toBeTruthy();
    // The fixture declares no kind, and a tagged package with no kind is a
    // provider plugin — that is what magpie does with a bare module.
    expect(screen.queryByTestId('discover-tagged')).toBeNull();
  });

  it('labels a cached tagged catalogue when the refresh failed', async () => {
    // The gateway keeps the last good copy rather than blanking the shelf, so the
    // page must say that is what is on screen — otherwise a stale list reads as
    // current, which is the failure mode this whole cache exists to avoid.
    vi.mocked(api.marketTagged).mockResolvedValue({ available: true, generated: null, fetched_at: 1, error: 'timed out', plugins: [
      { spec: 'github:owner/tagged', package: 'tagged-pkg', repo: 'owner/tagged', owner: 'owner', stars: 99, pushed: null, license: 'MIT', description: null, kind: 'provider', icon: null },
    ] });
    mount();
    fireEvent.click(await screen.findByTestId('plugins-market'));
    const note = await screen.findByTestId('tagged-stale');
    expect(note.textContent).toContain('timed out');
    // The rows are still there: a failed refresh must not hide a readable list.
    expect(await screen.findByTestId('tagged-github:owner/tagged')).toBeTruthy();
  });


  it('shows the week picks, category counts and npm downloads', async () => {
    mount();
    fireEvent.click(await screen.findByTestId('plugins-market'));
    expect(await screen.findByTestId('discover-hero-@magpie-community/opencode-demo-auth')).toBeTruthy();
    // npm search stats arrive after the catalogue, so the download figure is
    // asynchronous; the rank block starts as "community picks" and fills in.
    await waitFor(() => expect(screen.getByTestId('discover-most-downloaded').textContent).toContain('12.3k'));
    expect(screen.getByTestId('discover-replaces').textContent).toContain('Agent Demo');
    // The kind counts now describe both catalogues: the curated fixture has one
    // provider, and the tagged fixture (no declared kind) is a provider too.
    expect(screen.getByTestId('discover-kind-provider').textContent).toContain('2');
    expect(screen.getByTestId('discover-kind-agent').textContent).toContain('1');
  });

  it('filters by category and search', async () => {
    mount();
    fireEvent.click(await screen.findByTestId('plugins-market'));
    await screen.findByTestId('market-entry-@magpie-community/opencode-demo-auth');
    fireEvent.click(screen.getByTestId('discover-kind-agent'));
    await waitFor(() => expect(screen.queryByTestId(`market-entry-${PACKAGE}`)).toBeNull());
    expect(screen.getByTestId('market-entry-@magpie-community/agent-demo')).toBeTruthy();
    fireEvent.change(screen.getByTestId('discover-search'), { target: { value: 'agent demo' } });
    expect(screen.getByTestId('market-entry-@magpie-community/agent-demo')).toBeTruthy();
    fireEvent.change(screen.getByTestId('discover-search'), { target: { value: 'nothing-here' } });
    expect(screen.getByTestId('discover-empty')).toBeTruthy();
  });

  it('keeps the installed list usable when the catalogue is offline', async () => {
    vi.mocked(api.market).mockResolvedValue({
      configured: true, source_url: null, fetched_at: null, stale: false, never_fetched: true, entries: [],
    });
    vi.mocked(api.refreshMarket).mockRejectedValue(new Error('offline'));
    vi.mocked(api.marketTagged).mockResolvedValue({ available: true, generated: null, fetched_at: 0, plugins: [] });
    vi.mocked(api.marketPackages).mockResolvedValue({
      packages: [installed()], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' },
    });
    mount();
    // Installed packages are local; a dead remote directory must not put an
    // error banner over a list that still works.
    await screen.findByTestId('plugin-pkg_a');
    expect(screen.queryByRole('alert')).toBeNull();
    fireEvent.click(screen.getByTestId('plugins-market'));
    // Discover has no cache: reason + retry, never "0 plugins" or empty shelves.
    expect(await screen.findByRole('alert')).toBeTruthy();
    expect(screen.queryByTestId('discover-empty')).toBeNull();
    expect(screen.queryByTestId('discover-hero-@magpie-community/opencode-demo-auth')).toBeNull();
    // The tab itself must not read "Discover 0" either.
    expect(screen.getByTestId('plugins-tab-discover').textContent).not.toContain('0');
  });

  it('keeps a cached catalogue visible when refresh fails', async () => {
    vi.mocked(api.market).mockResolvedValue({ ...market, stale: true });
    vi.mocked(api.refreshMarket).mockRejectedValue(new Error('offline'));
    mount();
    fireEvent.click(await screen.findByTestId('plugins-market'));
    expect(await screen.findByTestId('market-entry-@magpie-community/opencode-demo-auth')).toBeTruthy();
    expect(screen.getByTestId('market-refresh-quiet')).toBeTruthy();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('installs the newest exact version and enables it', async () => {
    vi.mocked(api.marketPackages).mockResolvedValue({ packages: [], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } });
    vi.mocked(api.marketPackageLatest).mockResolvedValue({ package: PACKAGE, version: '0.2.74', source: 'npm' });
    const install = vi.spyOn(api, 'installMarketPackage').mockResolvedValue(installed({ id: 'pkg_new', version: '0.2.74' }));
    const enable = vi.spyOn(api, 'enableMarketPackage').mockResolvedValue(installed({ id: 'pkg_new', version: '0.2.74' }));
    mount();
    fireEvent.click(await screen.findByTestId('plugins-market'));
    await screen.findByTestId('discover-search');
    const button = await screen.findByTestId(`discover-install-${PACKAGE}`);
    fireEvent.click(button);
    await waitFor(() => expect(install).toHaveBeenCalledWith(PACKAGE, '0.2.74'));
    await waitFor(() => expect(enable).toHaveBeenCalledWith('pkg_new'));
  });

  it('shows an update and updates the installed package', async () => {
    vi.mocked(api.marketPackages).mockResolvedValue({ packages: [installed()], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } });
    vi.mocked(api.packageUpdates).mockResolvedValue({
      packages: [{
        package: PACKAGE, latest_version: '0.2.74', latest_reported: '0.2.74', source: 'npm',
        installed_versions: ['0.2.70'], update_available: true, error: null,
      }],
    });
    const install = vi.spyOn(api, 'installMarketPackage').mockResolvedValue(installed({ id: 'pkg_new', version: '0.2.74' }));
    const enable = vi.spyOn(api, 'enableMarketPackage').mockResolvedValue(installed({ id: 'pkg_new', version: '0.2.74' }));
    mount();
    expect(await screen.findByTestId('plugins-updates')).toBeTruthy();
    fireEvent.click(screen.getByTestId('plugin-update-pkg_a'));
    await waitFor(() => expect(install).toHaveBeenCalledWith(PACKAGE, '0.2.74', { allowUnlisted: true }));
    await waitFor(() => expect(enable).toHaveBeenCalledWith('pkg_new'));
    // The recheck walks every installed package and can take a while; the row must
    // leave the banner as soon as it is updated, or a second click asks to install
    // the version that is already active.
    await waitFor(() => expect(screen.queryByTestId('plugins-updates')).toBeNull());
  });

  it('activates an already installed latest version instead of reporting a 409', async () => {
    vi.mocked(api.marketPackages)
      .mockResolvedValueOnce({ packages: [installed()], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } })
      .mockResolvedValue({
        packages: [installed(), installed({ id: 'pkg_latest', version: '0.2.74', active: false, status: 'installed' })],
        runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' },
      });
    vi.mocked(api.packageUpdates).mockResolvedValue({
      packages: [{
        package: PACKAGE, latest_version: '0.2.74', latest_reported: '0.2.74', source: 'npm',
        installed_versions: ['0.2.70', '0.2.74'], update_available: true, error: null,
      }],
    });
    vi.spyOn(api, 'installMarketPackage').mockRejectedValue(new ApiError(409, 'PACKAGE_ALREADY_INSTALLED'));
    const enable = vi.spyOn(api, 'enableMarketPackage').mockResolvedValue(installed({ id: 'pkg_latest', version: '0.2.74' }));
    mount();
    fireEvent.click(await screen.findByTestId('plugin-update-pkg_a'));
    await waitFor(() => expect(enable).toHaveBeenCalledWith('pkg_latest'));
    expect(screen.queryByRole('alert')).toBeNull();
    expect(await screen.findByText('已更新 1 个插件。')).toBeTruthy();
  });

  it('updates a Discover card to the version the check reported, not the cached stats version', async () => {
    // The npm stats document is a weekly snapshot and can lag the release the
    // update check just saw. Clicking "update to 0.2.74" used to install 0.2.70
    // and leave the card offering the same update again.
    vi.mocked(api.marketPackages).mockResolvedValue({
      packages: [installed()], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' },
    });
    vi.mocked(api.marketStats).mockResolvedValue({
      available: true, fetched_at: 1,
      packages: { [PACKAGE]: { weekly_downloads: 1, monthly_downloads: 1, version: '0.2.70', publisher: null, repository: null, updated: null } },
    });
    vi.mocked(api.packageUpdates).mockResolvedValue({
      packages: [{
        package: PACKAGE, latest_version: '0.2.74', latest_reported: '0.2.74', source: 'npm',
        installed_versions: ['0.2.70'], update_available: true, error: null,
      }],
    });
    const install = vi.spyOn(api, 'installMarketPackage').mockResolvedValue(installed({ id: 'pkg_new', version: '0.2.74' }));
    vi.spyOn(api, 'enableMarketPackage').mockResolvedValue(installed({ id: 'pkg_new', version: '0.2.74' }));
    mount();
    fireEvent.click(await screen.findByTestId('plugins-market'));
    fireEvent.click(await screen.findByTestId(`discover-update-${PACKAGE}`));
    await waitFor(() => expect(install).toHaveBeenCalledWith(PACKAGE, '0.2.74', { allowUnlisted: true }));
    // The recheck is slow; the card must leave the update state now, not after it.
    await waitFor(() => expect(screen.queryByTestId(`discover-update-${PACKAGE}`)).toBeNull());
  });

  it('renders a named tagged icon as initials, never as a broken relative URL', async () => {
    vi.mocked(api.marketTagged).mockResolvedValue({ available: true, generated: null, fetched_at: 1, plugins: [
      { spec: 'github:owner/tagged', package: 'tagged-pkg', repo: 'owner/tagged', owner: 'owner', stars: 99, pushed: null, license: 'MIT', description: 'Tagged description', kind: 'provider', icon: 'cline' },
    ] });
    mount();
    fireEvent.click(await screen.findByTestId('plugins-market'));
    fireEvent.change(await screen.findByRole('combobox', { name: '来源：全部' }), { target: { value: 'github' } });
    const card = await screen.findByTestId('tagged-github:owner/tagged');
    expect(card.querySelector('.brand-initials')?.textContent).toBe('TP');
    expect(card.querySelector('img')).toBeNull();
  });

  it('shows a non-provider plugin as installed instead of asking it to sign in', async () => {
    vi.mocked(api.market).mockResolvedValue({
      ...market,
      entries: [entry({ category: 'tools', providers: [], known_provider_ids: [], name: 'Calc' })],
    });
    vi.mocked(api.marketPackages).mockResolvedValue({
      packages: [installed({ active: true, status: 'enabled' })],
      runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' },
    });
    mount();
    fireEvent.click(await screen.findByTestId('plugins-market'));
    const card = await screen.findByTestId(`market-entry-${PACKAGE}`);
    const done = within(card).getByTestId(`discover-installed-${PACKAGE}`);
    expect(done.textContent).toContain('已安装');
    expect(within(card).queryByText('登录')).toBeNull();
  });

  it('installs an explicitly allowed unlisted npm package without enabling it', async () => {
    const install = vi.spyOn(api, 'installMarketPackage').mockResolvedValue(installed({ id: 'pkg_u', package: 'unlisted-plugin', version: '1.0.0', active: false, status: 'installed' }));
    mount();
    fireEvent.click(await screen.findByTestId('plugins-market'));
    const form = await screen.findByTestId('discover-manual');
    fireEvent.change(within(form).getByRole('textbox'), { target: { value: 'unlisted-plugin' } });
    fireEvent.submit(form);
    fireEvent.click(await screen.findByTestId('confirm-ok'));
    await waitFor(() => expect(install).toHaveBeenCalledWith('unlisted-plugin', '1.0.0', { allowUnlisted: true }));
    expect(await screen.findByText(/尚未启用/)).toBeTruthy();
  });

  it('refuses a GitHub or folder spec in the manual field', async () => {
    const install = vi.spyOn(api, 'installMarketPackage');
    mount();
    fireEvent.click(await screen.findByTestId('plugins-market'));
    const form = await screen.findByTestId('discover-manual');
    fireEvent.change(within(form).getByRole('textbox'), { target: { value: 'github:owner/repo' } });
    fireEvent.submit(form);
    expect(await screen.findByText(/GitHub 仓库和本机目录暂不支持/)).toBeTruthy();
    expect(install).not.toHaveBeenCalled();
  });

  it('marks an unlisted installed package as unreviewed', async () => {
    const pkg = installed({ manifest: { ...installed().manifest, unreviewed: true } });
    vi.mocked(api.marketPackages).mockResolvedValue({ packages: [pkg], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } });
    mount();
    expect(await screen.findByText('未审查')).toBeTruthy();
  });

  it('installs a tagged repository through its spec, not npm', async () => {
    // These packages are published nowhere but GitHub, so the install goes
    // through the repository spec and the gateway pins the commit itself.
    const install = vi.spyOn(api, 'installMarketPackage').mockResolvedValue({
      ...installed(), id: 'pkg_tagged', package: 'tagged-pkg', version: 'abc123def456',
    });
    mount();
    fireEvent.click(await screen.findByTestId('plugins-market'));
    fireEvent.change(await screen.findByRole('combobox', { name: '来源：全部' }), { target: { value: 'github' } });
    const card = await screen.findByTestId('tagged-github:owner/tagged');
    expect(card.textContent).toContain('tagged-pkg');
    expect(card.textContent).toContain('99');
    expect(card.textContent).toContain('未审查');
    fireEvent.click(within(card).getByTestId('tagged-install-tagged-pkg'));
    await waitFor(() => expect(install).toHaveBeenCalled());
    const [name, version, options] = install.mock.calls[0];
    expect(name).toBe('tagged-pkg');
    expect(version).toBe('');
    expect(options).toEqual({ allowUnlisted: true, spec: 'github:owner/tagged' });
  });

  it('opens a tagged repository preview and shows the version it would take', async () => {
    // Clicking a card used to do nothing for tagged entries: they had no detail
    // drawer, and the version was nowhere on the card.
    vi.mocked(api.marketPackageLatest).mockResolvedValue({ package: 'tagged-pkg', version: '1.4.2', source: 'npm' });
    mount();
    fireEvent.click(await screen.findByTestId('plugins-market'));
    fireEvent.click(await screen.findByTestId('tagged-github:owner/tagged'));
    const drawer = await screen.findByTestId('tagged-detail');
    expect(drawer.textContent).toContain('tagged-pkg');
    expect(await within(drawer).findByText('v1.4.2')).toBeTruthy();
    expect(drawer.textContent).toContain('github:owner/tagged');
  });

  it('says why a repository install failed instead of failing silently', async () => {
    // A button that stops spinning with no message reads as "nothing happened".
    vi.spyOn(api, 'installMarketPackage').mockRejectedValue(new Error('PACKAGE_SPEC_NOT_FOUND'));
    mount();
    fireEvent.click(await screen.findByTestId('plugins-market'));
    fireEvent.change(await screen.findByRole('combobox', { name: '来源：全部' }), { target: { value: 'github' } });
    const card = await screen.findByTestId('tagged-github:owner/tagged');
    fireEvent.click(within(card).getByTestId('tagged-install-tagged-pkg'));
    const alert = await screen.findByTestId('discover-install-error');
    expect(alert.textContent).toContain('PACKAGE_SPEC_NOT_FOUND');
  });

  it('keeps the China mirror switch visible on the installed tab', async () => {
    vi.mocked(api.marketPackages).mockResolvedValue({
      packages: [installed()], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' },
    });
    mount();
    await screen.findByTestId('plugin-pkg_a');
    expect(screen.getByTestId('market-mirror-toggle')).toBeTruthy();
  });

  it('renders a named registry icon as initials, never as a broken relative URL', async () => {
    vi.mocked(api.market).mockResolvedValue({
      ...market,
      entries: [entry({ icon: 'cline', name: 'Cline' })],
    });
    mount();
    fireEvent.click(await screen.findByTestId('plugins-market'));
    const card = await screen.findByTestId(`market-entry-${PACKAGE}`);
    const logo = card.querySelector('.brand-initials');
    expect(logo?.textContent).toBe('CL');
    expect(card.querySelector('img')).toBeNull();
  });

  it('renders an absolute registry icon as an image', async () => {
    vi.mocked(api.market).mockResolvedValue({
      ...market,
      entries: [entry({ icon: 'https://example.invalid/logo.png', name: 'Demo' })],
    });
    mount();
    fireEvent.click(await screen.findByTestId('plugins-market'));
    const card = await screen.findByTestId(`market-entry-${PACKAGE}`);
    const img = card.querySelector('img');
    expect(img?.getAttribute('src')).toBe('https://example.invalid/logo.png');
  });

  it('turns the persisted China mirror on', async () => {
    let on = false;
    vi.mocked(api.marketMirror).mockImplementation(async () => ({ on, npm_registry: on ? 'https://registry.npmmirror.com' : 'https://registry.npmjs.org', dist_base: 'https://raw.githubusercontent.com/x/', source: on ? 'mirror' as const : 'primary' as const }));
    const setMirror = vi.spyOn(api, 'setMarketMirror').mockImplementation(async (next: boolean) => {
      on = next;
      return { on, npm_registry: 'https://registry.npmmirror.com', dist_base: 'https://cdn.jsdelivr.net/x/', source: 'mirror' as const };
    });
    mount();
    fireEvent.click(await screen.findByTestId('plugins-market'));
    const toggle = await screen.findByTestId('market-mirror-toggle');
    expect(toggle.getAttribute('aria-checked')).toBe('false');
    fireEvent.click(toggle);
    await waitFor(() => expect(setMirror).toHaveBeenCalledWith(true));
    expect(await screen.findByText(/已切换为国内镜像/)).toBeTruthy();
  });

  it('refreshes a stale catalogue when the page opens', async () => {
    // `stale` is what the gateway reports about its own cache; the console asks
    // for a refresh only when that is true or nothing was ever fetched.
    vi.mocked(api.market).mockResolvedValue({ ...market, stale: true, fetched_at: Date.now() - 3 * 60 * 60 * 1000 });
    const refresh = vi.spyOn(api, 'refreshMarket').mockResolvedValue(market);
    mount();
    await waitFor(() => expect(refresh).toHaveBeenCalled());
  });

  it('checks for updates automatically when packages are installed', async () => {
    vi.mocked(api.marketPackages).mockResolvedValue({ packages: [installed()], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } });
    const updates = vi.spyOn(api, 'packageUpdates').mockResolvedValue({ packages: [] });
    mount();
    await screen.findByTestId('plugin-pkg_a');
    await waitFor(() => expect(updates).toHaveBeenCalled());
  });
});
