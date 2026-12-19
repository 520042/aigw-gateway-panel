// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { PluginsPage } from '../src/pages/Plugins';
import { ConnectionModelsAndGroups } from '../src/pages/models/ConnectionModelsAndGroups';
import { api } from '../src/lib/api';
import type { InstalledPackage } from '../src/lib/types';

const pageSession = {
  token: 't', expires_at: 1, base: '/pkg-page/pkg_page/t', frame_url: '/pkg-page/pkg_page/t/page/index.html',
  service_port: null, service_error: null,
  page: { file: 'page/index.html', permissions: [] },
};

function agentPackage(overrides: Partial<InstalledPackage> = {}): InstalledPackage {
  return {
    id: 'pkg_agent', package: '@magpie-community/agent-demo', version: '0.1.0',
    integrity: 'sha512-x', sha256: 'a'.repeat(64), size_bytes: 1, installed_at: 1,
    active: true, disabled_at: null, status: 'enabled', files: ['package.json'],
    runnable: true, blocked_reason: '',
    manifest: {
      name: '@magpie-community/agent-demo', version: '0.1.0', kind: 'agent', provider_ids: [],
      has_install_scripts: false, os: null, cpu: null, agent: true, description: 'Agent demo',
    },
    ...overrides,
  } as InstalledPackage;
}

function client() {
  return new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
}

function mount(node: React.ReactNode) {
  return render(<QueryClientProvider client={client()}><PreferencesProvider>{node}</PreferencesProvider></QueryClientProvider>);
}

beforeEach(() => {
  vi.spyOn(api, 'marketPackages').mockResolvedValue({ packages: [], runtime: { supported: true, reason: null } });
  vi.spyOn(api, 'pluginPanels').mockResolvedValue({ panels: [], pages: [], entries: [] });
  vi.spyOn(api, 'pluginActions').mockResolvedValue({ actions: [] });
  vi.spyOn(api, 'market').mockResolvedValue({
    configured: true, source_url: null, fetched_at: 1, stale: false, never_fetched: false, entries: [],
  });
  vi.spyOn(api, 'marketTagged').mockResolvedValue({ available: false, generated: null, fetched_at: 1, plugins: [] });
  vi.spyOn(api, 'marketStats').mockResolvedValue({ available: false, fetched_at: null, packages: {} });
  vi.spyOn(api, 'packageUpdates').mockResolvedValue({ packages: [] } as never);
  vi.spyOn(api, 'modelCatalogue').mockResolvedValue({ connections: [] });
  vi.spyOn(api, 'providers').mockResolvedValue({ providers: [], skipped: [] } as never);
  vi.spyOn(api, 'providerConnections').mockResolvedValue([]);
  vi.spyOn(api, 'groups').mockResolvedValue([]);
  vi.spyOn(api, 'openPluginPage').mockResolvedValue(pageSession);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('the Agents tab', () => {
  it('lists agent packages, opens their config, and offers a page row item', async () => {
    vi.mocked(api.marketPackages).mockResolvedValue({
      packages: [agentPackage()], runtime: { supported: true, reason: null },
    });
    vi.mocked(api.pluginActions).mockResolvedValue({ actions: [{
      package_id: 'pkg_page', package: '@magpie-community/page-demo', name: 'Page demo',
      page_title: 'Usage board', id: 'inspect', menu: 'agent',
      title: 'Inspect agent', titles: { zh: '检查 Agent' },
    }] });
    vi.mocked(api.openPluginPage).mockResolvedValue(pageSession);
    mount(<PluginsPage />);

    fireEvent.click(await screen.findByTestId('plugins-tab-agents'));
    const row = await screen.findByTestId('agent-row-pkg_agent');
    expect(screen.getByTestId('agent-configure-pkg_agent')).toBeTruthy();
    // The Agents tab is its own surface: neither the installed list nor the
    // Discover panel may stay mounted behind it.
    expect(screen.queryByTestId('installed-search')).toBeNull();
    expect(screen.queryByTestId('discover-refresh')).toBeNull();

    fireEvent.contextMenu(row);
    fireEvent.click(await screen.findByText('检查 Agent'));
    await waitFor(() => expect(api.openPluginPage).toHaveBeenCalledWith('pkg_page'));
    // The page is told which agent row, not the row's whole record.
    expect(screen.getByRole('dialog', { name: '检查 Agent' })).toBeTruthy();
  });
});

describe('a page replacing the routing surface', () => {
  it('draws the plugin where the group controls were and keeps the model catalogue', async () => {
    vi.mocked(api.pluginPanels).mockResolvedValue({
      panels: [],
      pages: [{
        package_id: 'pkg_route', package: '@magpie-community/routing-demo', name: 'Routing demo',
        title: 'Routing board', replaces: 'routing', permissions: ['providers:list'],
      }],
      entries: [],
    });
    vi.mocked(api.openPluginPage).mockResolvedValue(pageSession);
    mount(<ConnectionModelsAndGroups />);

    expect(await screen.findByTestId('plugin-page-routing')).toBeTruthy();
    expect(screen.queryByTestId('group-panel')).toBeNull();
    fireEvent.click(screen.getByTestId('models-tab-catalogue'));
    expect(await screen.findByTestId('model-catalogue')).toBeTruthy();
    await waitFor(() => expect(api.openPluginPage).toHaveBeenCalledWith('pkg_route'));
  });

  it('keeps the group controls when no page asks for them', async () => {
    mount(<ConnectionModelsAndGroups />);
    expect(await screen.findByTestId('group-panel')).toBeTruthy();
    expect(screen.queryByTestId('plugin-page-routing')).toBeNull();
    expect(api.openPluginPage).not.toHaveBeenCalled();
  });
});
