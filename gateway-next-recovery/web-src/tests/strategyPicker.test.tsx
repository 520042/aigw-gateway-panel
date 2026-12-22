// @vitest-environment jsdom
//
// The strategy picker names the built-ins and every strategy an enabled gateway
// package declares. A fallback (the plugin failed) must be visible on the plan,
// because the order shown is then the listed one, not what the plugin said.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { ModelsPage } from '../src/pages/Models';
import { api } from '../src/lib/api';
import type { ProviderConnection, RouteGroup } from '../src/lib/types';

const connection = (): ProviderConnection => ({
  id: 'pc_a', provider_id: 'river', display_name: 'River', site: null,
  implementation_kind: 'first_party', implementation_id: 'openai-compatible',
  package_name: null, package_version: null, package_sha256: null,
  execution_fingerprint: null, base_url: 'https://river.example/v1', allow_private: false,
  auth_kind: 'none', credential_ref: null, capabilities: ['chat', 'models'], checkin_enabled: true,
  enabled: true, status: 'ready', last_error: null, revision: 1, created_at: 1, updated_at: 1,
});

const group = (strategy: RouteGroup['strategy']): RouteGroup => ({
  name: 'hand', description: null, strategy,
  members: [{ source_id: 'pc_a', model: 'model-a', weight: 1 }],
  enabled: true, position: 0,
});

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider><ModelsPage /></PreferencesProvider></QueryClientProvider>);
}

beforeEach(() => {
  const values = new Map<string, string>();
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: { getItem: (k: string) => values.get(k) ?? null, setItem: (k: string, v: string) => { values.set(k, v); }, removeItem: (k: string) => { values.delete(k); }, clear: () => values.clear() },
  });
  vi.spyOn(window, 'confirm').mockReturnValue(true);
  vi.spyOn(api, 'providerConnections').mockResolvedValue([connection()]);
  vi.spyOn(api, 'providerConnectionModels').mockResolvedValue([]);
  vi.spyOn(api, 'modelCatalogue').mockResolvedValue({
    connections: [{
      id: 'pc_a', provider_id: 'river', display_name: 'River', enabled: true,
      capabilities: ['chat', 'models'],
      models: [{
        model: 'model-a', display_name: null, owned_by: null, context_window: null,
        max_output_tokens: null, modalities: ['text'], reasoning: false, free: false,
        status: 'available', in_groups: [{ name: 'hand', position: 0 }],
      }],
    }],
  });
  vi.spyOn(api, 'groups').mockResolvedValue([group('order')]);
  vi.spyOn(api, 'strategies').mockResolvedValue({
    builtin: ['order', 'rotate', 'weighted', 'expiring', 'most_left'],
    plugins: [{ id: 'reserve/ceiling', name: 'ceiling', package: '@magpie-community/middleware-reserve', package_id: 'pkg_gw' }],
  });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('plugin strategies in the group picker', () => {
  it('offers a declared strategy and saves it by its <short>/<name> id', async () => {
    const save = vi.spyOn(api, 'saveGroup').mockResolvedValue(group('reserve/ceiling'));
    mount();
    const row = await screen.findByTestId('group-hand');
    fireEvent.click(within(row).getByRole('button', { expanded: false }));
    const select = await within(row).findByTestId('group-strategy-hand');
    // The option exists with the id the gateway expects; the label is the id
    // because a plugin strategy has no built-in translation.
    await waitFor(() => expect(within(select).getByRole('option', { name: 'reserve/ceiling' })).toBeTruthy());
    fireEvent.change(select, { target: { value: 'reserve/ceiling' } });
    fireEvent.click(within(row).getByTestId('group-save'));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({ strategy: 'reserve/ceiling' })));
  });

  it('keeps a strategy whose package is gone selectable instead of changing it', async () => {
    vi.mocked(api.groups).mockResolvedValue([group('gone/strategy' as RouteGroup['strategy'])]);
    mount();
    const row = await screen.findByTestId('group-hand');
    fireEvent.click(within(row).getByRole('button', { expanded: false }));
    const select = await within(row).findByTestId('group-strategy-hand') as HTMLSelectElement;
    await waitFor(() => expect(select.value).toBe('gone/strategy'));
    expect(within(select).getByRole('option', { name: 'gone/strategy' })).toBeTruthy();
  });

  it('offers the allowance-driven pace and smart strategies', async () => {
    mount();
    const row = await screen.findByTestId('group-hand');
    fireEvent.click(within(row).getByRole('button', { expanded: false }));
    const select = await within(row).findByTestId('group-strategy-hand') as HTMLSelectElement;
    await waitFor(() => expect(within(select).getByRole('option', { name: '到期前用完' })).toBeTruthy());
    expect(within(select).getByRole('option', { name: '额度优先' })).toBeTruthy();
    fireEvent.change(select, { target: { value: 'pace' } });
    expect(select.value).toBe('pace');
  });

  it('says on the plan when the plugin strategy fell back to the listed order', async () => {
    vi.mocked(api.groups).mockResolvedValue([group('reserve/ceiling' as RouteGroup['strategy'])]);
    vi.spyOn(api, 'groupPlan').mockResolvedValue({
      name: 'hand', strategy: 'reserve/ceiling', strategy_fallback: 'the vendor said no',
      members: [{
        source_id: 'pc_a', model: 'model-a', position: 0, state: 'unknown',
        reason: 'allowance_unknown', cooling_until: null, expires_at: null,
        left_share: null, provenance: 'none', read_at: null, load: null, busy: false,
      }],
    });
    mount();
    const row = await screen.findByTestId('group-hand');
    fireEvent.click(within(row).getByRole('button', { expanded: false }));
    const note = await screen.findByTestId('group-plan-fallback-hand');
    expect(note.textContent).toContain('the vendor said no');
  });
});
