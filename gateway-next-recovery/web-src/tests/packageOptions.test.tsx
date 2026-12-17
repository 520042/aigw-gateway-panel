// @vitest-environment jsdom
//
// The options editor: a JSON object is saved, invalid JSON never leaves the
// drawer, and clearing goes back to the package defaults (not to `{}`).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { PluginsPage } from '../src/pages/Plugins';
import { api } from '../src/lib/api';
import type { InstalledPackage } from '../src/lib/types';

const pkg = (): InstalledPackage => ({
  id: 'pkg_opts', package: '@magpie-community/middleware-reserve', version: '0.1.0',
  integrity: 'sha512-a', sha256: 'a'.repeat(64), size_bytes: 1, installed_at: 1,
  active: true, disabled_at: null, status: 'enabled',
  manifest: {
    name: '@magpie-community/middleware-reserve', version: '0.1.0', kind: 'middleware',
    provider_ids: [], has_install_scripts: false, os: null, cpu: null,
    has_options: true, gateway: true,
  },
  files: [], runnable: true, blocked_reason: '',
});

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
  vi.spyOn(api, 'marketPackages').mockResolvedValue({ packages: [pkg()], runtime: { supported: true, reason: '' } });
  vi.spyOn(api, 'market').mockResolvedValue({ entries: [], fetched_at: null, stale: false, source: null, error: null } as never);
  vi.spyOn(api, 'packageUpdates').mockResolvedValue({ packages: [] });
  vi.spyOn(api, 'marketStats').mockResolvedValue({ available: false, fetched_at: null, packages: {} });
  vi.spyOn(api, 'providers').mockResolvedValue({ providers: [], skipped: [] });
  vi.spyOn(api, 'providerConnections').mockResolvedValue([]);
  vi.spyOn(api, 'strategies').mockResolvedValue({ builtin: ['order'], plugins: [] });
  vi.spyOn(api, 'packageOptions').mockResolvedValue({
    defaults: { ceiling: 80 }, options: null, effective: { ceiling: 80 },
  });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('package options', () => {
  it('saves a JSON object and clears the override back to the defaults', async () => {
    const save = vi.spyOn(api, 'savePackageOptions')
      .mockResolvedValueOnce({ defaults: { ceiling: 80 }, options: { ceiling: 20 }, effective: { ceiling: 20 } })
      .mockResolvedValueOnce({ defaults: { ceiling: 80 }, options: null, effective: { ceiling: 80 } });
    mount();
    fireEvent.click(await screen.findByTestId('plugin-options-pkg_opts'));
    const input = await screen.findByTestId('package-options-input') as HTMLTextAreaElement;
    // Starts from the declared defaults when no override exists.
    expect(input.value).toContain('80');
    fireEvent.change(input, { target: { value: '{"ceiling": 20}' } });
    fireEvent.click(screen.getByTestId('package-options-save'));
    await waitFor(() => expect(save).toHaveBeenCalledWith('pkg_opts', { ceiling: 20 }));

    fireEvent.click(screen.getByTestId('package-options-clear'));
    await waitFor(() => expect(save).toHaveBeenLastCalledWith('pkg_opts', null));
  });

  it('keeps invalid JSON local instead of sending it', async () => {
    const save = vi.spyOn(api, 'savePackageOptions');
    mount();
    fireEvent.click(await screen.findByTestId('plugin-options-pkg_opts'));
    const input = await screen.findByTestId('package-options-input');
    fireEvent.change(input, { target: { value: '{not json' } });
    fireEvent.click(screen.getByTestId('package-options-save'));
    await waitFor(() => expect(screen.getByTestId('package-options-drawer').textContent).toContain('不是合法的 JSON'));
    expect(save).not.toHaveBeenCalled();
  });
});
