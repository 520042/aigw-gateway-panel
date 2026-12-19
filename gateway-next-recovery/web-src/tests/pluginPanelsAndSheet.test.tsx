// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { PluginPanels } from '../src/pages/plugins/PluginPanel';
import { PluginPage } from '../src/pages/plugins/PluginPage';
import { PluginSheetHost } from '../src/pages/plugins/PluginSheet';
import { ProvidersPage } from '../src/pages/Providers';
import { api } from '../src/lib/api';
import { requestPluginSheet, subscribePluginSheet } from '../src/lib/pluginSheet';
import type { PluginPanelInfo, ProviderConnection } from '../src/lib/types';

const panel: PluginPanelInfo = {
  package_id: 'pkg_page', package: '@magpie-community/page-usage-demo',
  name: '@magpie-community/page-usage-demo', title: 'Top models',
  slot: 'usage', file: 'page/panel.html', permissions: ['usage:summary'],
};

const connection = (overrides: Partial<ProviderConnection> = {}): ProviderConnection => ({
  id: 'pc_a', provider_id: 'river', display_name: 'River', site: 'river.example',
  implementation_kind: 'first_party', implementation_id: 'openai-compatible',
  package_name: null, package_version: null, package_sha256: null,
  execution_fingerprint: null, base_url: 'https://river.example/v1', allow_private: false,
  auth_kind: 'api_key', credential_ref: 'sub_river',
  capabilities: ['chat', 'models'], enabled: true, checkin_enabled: true, status: 'ready', last_error: null,
  revision: 1, created_at: 1, updated_at: 1, ...overrides,
});

function client() {
  return new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
}

beforeEach(() => {
  vi.spyOn(api, 'pluginPanels').mockResolvedValue({ panels: [], pages: [], entries: [] });
  vi.spyOn(api, 'pluginActions').mockResolvedValue({ actions: [] });
});
afterEach(() => {
  requestPluginSheet(null);
  cleanup();
  vi.restoreAllMocks();
});

describe('plugin panels', () => {
  it('draws a declared panel and says so when it never answers', async () => {
    vi.spyOn(api, 'pluginPanels').mockResolvedValue({ panels: [panel], pages: [], entries: [] });
    vi.spyOn(api, 'openPluginPage').mockRejectedValue(new Error('service unavailable'));
    const { container } = render(<QueryClientProvider client={client()}><PreferencesProvider>
      <PluginPanels slot="usage" />
    </PreferencesProvider></QueryClientProvider>);
    expect(await screen.findByText('Top models')).toBeTruthy();
    // The open itself failed; the card keeps its place and says so the way the
    // reference spells it: "{name} stopped working" with a retry.
    expect(await screen.findByText(/Top models 停止了工作/)).toBeTruthy();
    expect(container.querySelector('[data-testid="plugin-panel-pkg_page:page/panel.html"]')).toBeTruthy();
  });

  it('retries a page whose open failed instead of staying on the spinner', async () => {
    const page = {
      token: 't', expires_at: 1, base: '/pkg-page/pkg_page/t', frame_url: '/pkg-page/pkg_page/t/page/index.html',
      service_port: null, service_error: null,
      page: { file: 'page/index.html', permissions: [] },
    };
    const open = vi.spyOn(api, 'openPluginPage').mockRejectedValueOnce(new Error('offline')).mockResolvedValue(page);
    render(<QueryClientProvider client={client()}><PreferencesProvider>
      <PluginPage packageId="pkg_page" title="Usage" onClose={() => {}} />
    </PreferencesProvider></QueryClientProvider>);
    fireEvent.click(await screen.findByRole('button', { name: '重试' }));
    await waitFor(() => expect(open).toHaveBeenCalledTimes(2));
    expect(await screen.findByTitle('Usage')).toBeTruthy();
  });

  it('sizes the frame from the height the page reports', async () => {
    vi.spyOn(api, 'pluginPanels').mockResolvedValue({ panels: [panel], pages: [], entries: [] });
    vi.spyOn(api, 'openPluginPage').mockResolvedValue({
      token: 't', expires_at: 1, base: '/pkg-page/pkg_page/t', frame_url: '/pkg-page/pkg_page/t/page/panel.html',
      service_port: null, service_error: null,
      page: { file: 'page/panel.html', permissions: ['usage:summary'] },
    });
    const { container } = render(<QueryClientProvider client={client()}><PreferencesProvider>
      <PluginPanels slot="usage" />
    </PreferencesProvider></QueryClientProvider>);
    const frame = await waitFor(() => {
      const node = container.querySelector('iframe');
      expect(node).toBeTruthy();
      return node as HTMLIFrameElement;
    });
    // The bridge's own message, from the frame's window. jsdom may still be
    // replacing the frame's contentWindow when the element first appears, so
    // retry the message until the listener has taken it (the same assertion).
    await waitFor(() => {
      window.dispatchEvent(new MessageEvent('message', {
        data: { magpiePanelHeight: true, height: 320 },
        source: frame.contentWindow,
      }));
      expect(frame.style.height).toBe('320px');
    });
    // The reference's cap: a page cannot push the console around forever.
    await waitFor(() => {
      window.dispatchEvent(new MessageEvent('message', {
        data: { magpiePanelHeight: true, height: 9000 },
        source: frame.contentWindow,
      }));
      expect(frame.style.height).toBe('2400px');
    });
  });

  it('refuses to stack an install sheet while another dialog is open', async () => {
    vi.spyOn(api, 'pluginPanels').mockResolvedValue({ panels: [panel], pages: [], entries: [] });
    vi.spyOn(api, 'openPluginPage').mockResolvedValue({
      token: 't', expires_at: 1, base: '/pkg-page/pkg_page/t', frame_url: '/pkg-page/pkg_page/t/page/panel.html',
      service_port: null, service_error: null,
      page: { file: 'page/panel.html', permissions: ['usage:summary'] },
    });
    const { container } = render(<QueryClientProvider client={client()}><PreferencesProvider>
      <PluginPanels slot="usage" />
    </PreferencesProvider></QueryClientProvider>);
    const frame = await waitFor(() => {
      const node = container.querySelector('iframe');
      expect(node).toBeTruthy();
      return node as HTMLIFrameElement;
    });
    const dialog = document.createElement('dialog');
    dialog.setAttribute('open', '');
    document.body.appendChild(dialog);
    const opened: string[] = [];
    const unsubscribe = subscribePluginSheet(name => { if (name) opened.push(name); });
    try {
      window.dispatchEvent(new MessageEvent('message', {
        data: { magpieBridge: true, id: 7, kind: 'openPlugin', payload: { name: '@scope/other' } },
        source: frame.contentWindow,
      }));
      await new Promise(resolve => setTimeout(resolve, 50));
      expect(opened).toEqual([]);
    } finally {
      unsubscribe();
      dialog.remove();
    }
  });
});

describe('the install sheet a page asks for', () => {
  it('opens on request and installs only when its button is pressed', async () => {
    vi.spyOn(api, 'market').mockResolvedValue({
      configured: true, source_url: null, fetched_at: 1, stale: false, never_fetched: false,
      entries: [{
        package: '@magpie-community/page-usage-demo', name: 'Usage demo', category: 'page',
        providers: [], known_provider_ids: [], summary: { en: 'Usage page', zh: '用量页' },
        icon: null, community: true, replaces: null, supported: true, runnable: true, blocked_reason: '',
      }],
    });
    vi.spyOn(api, 'marketPackages').mockResolvedValue({ packages: [], runtime: { supported: true, reason: null } });
    vi.spyOn(api, 'marketStats').mockResolvedValue({ available: false, fetched_at: null, packages: {} });
    vi.spyOn(api, 'marketPackageLatest').mockResolvedValue({ package: '@magpie-community/page-usage-demo', version: '0.1.0', source: 'npm' });
    vi.spyOn(api, 'installMarketPackage').mockResolvedValue({ id: 'pkg_new' } as never);
    vi.spyOn(api, 'enableMarketPackage').mockResolvedValue({ id: 'pkg_new' } as never);
    render(<QueryClientProvider client={client()}><PreferencesProvider><PluginSheetHost /></PreferencesProvider></QueryClientProvider>);

    requestPluginSheet('@magpie-community/page-usage-demo');
    const install = await screen.findByTestId('plugin-sheet-install');
    // Opening the sheet installed nothing.
    expect(api.installMarketPackage).not.toHaveBeenCalled();
    fireEvent.click(install);
    await waitFor(() => expect(api.installMarketPackage).toHaveBeenCalledWith(
      '@magpie-community/page-usage-demo', '0.1.0',
    ));
    await waitFor(() => expect(api.enableMarketPackage).toHaveBeenCalledWith('pkg_new'));
  });

  it('offers Manage, not Install, when only an inactive copy is on disk', async () => {
    vi.spyOn(api, 'market').mockResolvedValue({
      configured: true, source_url: null, fetched_at: 1, stale: false, never_fetched: false,
      entries: [{
        package: '@magpie-community/page-usage-demo', name: 'Usage demo', category: 'page',
        providers: [], known_provider_ids: [], summary: { en: 'Usage page', zh: '用量页' },
        icon: null, community: true, replaces: null, supported: true, runnable: true, blocked_reason: '',
      }],
    });
    vi.spyOn(api, 'marketPackages').mockResolvedValue({
      packages: [{
        id: 'pkg_old', package: '@magpie-community/page-usage-demo', version: '0.1.0',
        active: false, status: 'installed', manifest: {}, files: [],
      } as never],
      runtime: { supported: true, reason: null },
    });
    vi.spyOn(api, 'marketPackageLatest').mockResolvedValue({ package: '@magpie-community/page-usage-demo', version: '0.1.0', source: 'npm' });
    vi.spyOn(api, 'marketStats').mockResolvedValue({ available: false, fetched_at: null, packages: {} });
    render(<QueryClientProvider client={client()}><PreferencesProvider><PluginSheetHost /></PreferencesProvider></QueryClientProvider>);
    requestPluginSheet('@magpie-community/page-usage-demo');
    expect(await screen.findByTestId('plugin-sheet-held')).toBeTruthy();
    expect(screen.queryByTestId('plugin-sheet-install')).toBeNull();
  });
});

describe('plugin items in a provider row', () => {
  it('lists a declared item on right-click and opens the page with the row', async () => {
    vi.spyOn(api, 'providerConnections').mockResolvedValue([connection()]);
    vi.spyOn(api, 'pluginActions').mockResolvedValue({ actions: [{
      package_id: 'pkg_page', package: '@magpie-community/page-usage-demo', name: 'Usage demo',
      page_title: 'Balance', id: 'check', menu: 'provider',
      title: 'Check balance', titles: { zh: '查余额' },
    }] });
    vi.spyOn(api, 'openPluginPage').mockResolvedValue({
      token: 't', expires_at: 1, base: '/pkg-page/pkg_page/t', frame_url: '/pkg-page/pkg_page/t/page/index.html',
      service_port: null, service_error: null,
      page: { file: 'page/index.html', permissions: [] },
    });
    render(<QueryClientProvider client={client()}><PreferencesProvider>
      <ProvidersPage />
    </PreferencesProvider></QueryClientProvider>);
    const card = await screen.findByTestId('connection-pc_a');
    fireEvent.contextMenu(card);
    const item = await screen.findByTestId('provider-action-menu');
    fireEvent.click(await screen.findByText('查余额'));
    await waitFor(() => expect(api.openPluginPage).toHaveBeenCalledWith('pkg_page'));
    expect(item).toBeTruthy();
  });
});
