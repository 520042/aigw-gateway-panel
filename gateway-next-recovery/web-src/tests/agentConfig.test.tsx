// @vitest-environment jsdom
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { PluginsPage } from '../src/pages/Plugins';
import { api } from '../src/lib/api';
import type { AgentPreview, InstalledPackage } from '../src/lib/types';

const agentPackage = (overrides: Partial<InstalledPackage> = {}): InstalledPackage => ({
  id: 'pkg_agent', package: '@magpie-community/agent-demo', version: '1.0.0',
  integrity: 'sha512-a', sha256: 'a'.repeat(64), size_bytes: 1, installed_at: 1,
  active: true, disabled_at: null, status: 'enabled',
  manifest: {
    name: '@magpie-community/agent-demo', version: '1.0.0', kind: 'agent', provider_ids: [],
    has_install_scripts: false, os: null, cpu: null, agent: true,
  },
  files: [], runnable: false, blocked_reason: 'PLUGIN_AGENT_RUNTIME_NOT_EXECUTED', ...overrides,
});

const preview = (overrides: Partial<AgentPreview> = {}): AgentPreview => ({
  agent: { id: 'demo', name: 'Demo' },
  notice: 'Restart the app.',
  gateway: { url: 'http://127.0.0.1:8830', v1: 'http://127.0.0.1:8830/v1', key: '<created on apply>' },
  models: [{ id: 'family/coder', name: 'Coder' }],
  model_key: 'model',
  paths_hash: 'hash-1',
  not_applied: ['library: this build does not write it'],
  warnings: [],
  files: [{
    path: '/home/u/.demo/settings.json',
    display: '~/.demo/settings.json',
    format: 'json',
    supported: true,
    reason: null,
    exists: true,
    changes: [
      { key: 'provider.magpie', current: null, next: { name: 'magpie' } },
      { key: 'model', current: 'old', next: 'magpie/family/coder' },
    ],
  }],
  ...overrides,
});

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider><PluginsPage /></PreferencesProvider></QueryClientProvider>);
}

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function () { this.setAttribute('open', ''); };
  HTMLDialogElement.prototype.close = function () { this.removeAttribute('open'); };
});
beforeEach(() => {
  const values = new Map<string, string>();
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: { getItem: (k: string) => values.get(k) ?? null, setItem: (k: string, v: string) => { values.set(k, v); }, removeItem: (k: string) => { values.delete(k); }, clear: () => values.clear() },
  });
  vi.spyOn(api, 'marketPackages').mockResolvedValue({ packages: [agentPackage()], runtime: { supported: true, reason: '' } });
  vi.spyOn(api, 'market').mockResolvedValue({ entries: [], fetched_at: null, stale: false, source: null, error: null } as never);
  vi.spyOn(api, 'packageUpdates').mockResolvedValue({ packages: [] });
  vi.spyOn(api, 'marketStats').mockResolvedValue({ available: false, fetched_at: null, packages: {} });
  vi.spyOn(api, 'providers').mockResolvedValue({ providers: [], skipped: [] });
  vi.spyOn(api, 'providerConnections').mockResolvedValue([]);
  vi.spyOn(api, 'agentPreview').mockResolvedValue(preview());
  vi.spyOn(window, 'confirm').mockReturnValue(true);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('agent configuration drawer', () => {
  it('offers the flow only for an enabled package that ships an agent module', async () => {
    mount();
    const button = await screen.findByTestId('plugin-agent-pkg_agent');
    expect(button.getAttribute('aria-label')).toBeTruthy();
    // A provider without an agent module has no such button.
    vi.mocked(api.marketPackages).mockResolvedValue({
      packages: [agentPackage({
        id: 'pkg_plain', status: 'enabled',
        manifest: { ...agentPackage().manifest, kind: 'provider', agent: false },
      })],
      runtime: { supported: true, reason: '' },
    });
    cleanup();
    mount();
    await screen.findByTestId('plugin-pkg_plain');
    expect(screen.queryByTestId('plugin-agent-pkg_plain')).toBeNull();
  });

  it('lists the exact files and keys before writing anything', async () => {
    mount();
    fireEvent.click(await screen.findByTestId('plugin-agent-pkg_agent'));
    const drawer = await screen.findByTestId('agent-config-drawer');
    await waitFor(() => expect(drawer.textContent).toContain('~/.demo/settings.json'));
    const applySpy = vi.spyOn(api, 'agentApply');
    expect(applySpy).not.toHaveBeenCalled();
    expect(drawer.textContent).toContain('provider.magpie');
    expect(drawer.textContent).toContain('magpie/family/coder');
    // The parts this build does not write are named, not silently skipped.
    expect(drawer.textContent).toContain('library');
    const apply = screen.getByTestId('agent-config-apply') as HTMLButtonElement;
    expect(apply.disabled).toBe(false);
  });

  it('applies only after the button, with the previewed key-set hash', async () => {
    vi.spyOn(api, 'agentApply').mockResolvedValue({
      applied: ['/home/u/.demo/settings.json'],
      backup: '/data/backups/agent-x',
      key_id: 'key_1',
      key_created: true,
      notice: 'Restart the app.',
    });
    mount();
    fireEvent.click(await screen.findByTestId('plugin-agent-pkg_agent'));
    const apply = await screen.findByTestId('agent-config-apply');
    fireEvent.click(apply);
    await waitFor(() => expect(api.agentApply).toHaveBeenCalledTimes(1));
    expect(vi.mocked(api.agentApply).mock.calls[0][1]).toMatchObject({ confirm: true, paths_hash: 'hash-1' });
    await waitFor(() => expect(screen.getByTestId('agent-config-drawer').textContent).toContain('/data/backups/agent-x'));
  });

  it('refuses to apply when a file cannot be edited, and says why', async () => {
    vi.mocked(api.agentPreview).mockResolvedValue(preview({
      files: [{
        path: '/home/u/.demo/a.yml', display: '~/.demo/a.yml', format: 'yaml',
        supported: false, reason: 'format: yaml is not edited by this build', exists: true,
        changes: [{ key: 'openai-api-base', current: null, next: 'http://x/v1' }],
      }],
    }));
    mount();
    fireEvent.click(await screen.findByTestId('plugin-agent-pkg_agent'));
    const apply = await screen.findByTestId('agent-config-apply') as HTMLButtonElement;
    await waitFor(() => expect(apply.disabled).toBe(true));
    expect(screen.getByTestId('agent-config-drawer').textContent).toContain('format: yaml');
  });

  it('restores the backed-up files on request', async () => {
    vi.spyOn(api, 'agentRestore').mockResolvedValue({
      restored: ['/home/u/.demo/settings.json'], removed: [], kept: [],
    });
    mount();
    fireEvent.click(await screen.findByTestId('plugin-agent-pkg_agent'));
    fireEvent.click(await screen.findByTestId('agent-config-restore'));
    await waitFor(() => expect(api.agentRestore).toHaveBeenCalledWith('pkg_agent'));
    await waitFor(() => expect(screen.getByTestId('agent-config-drawer').textContent).toMatch(/1/));
  });
});
