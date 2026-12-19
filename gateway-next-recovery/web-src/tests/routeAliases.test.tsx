// @vitest-environment jsdom
//
// The global alias chain was removed from the models page when the page was
// split into route groups and a model catalogue. The backend keeps the API for
// compatibility; the page no longer offers two competing "name → target" editors.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { ModelsPage } from '../src/pages/Models';
import { api } from '../src/lib/api';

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
  vi.spyOn(api, 'providerConnections').mockResolvedValue([]);
  vi.spyOn(api, 'groups').mockResolvedValue([]);
  vi.spyOn(api, 'modelCatalogue').mockResolvedValue({ connections: [] });
  vi.spyOn(api, 'pluginPanels').mockResolvedValue({ panels: [], pages: [], entries: [] });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('the models page', () => {
  it('no longer offers the global alias editor beside route groups', async () => {
    mount();
    expect(await screen.findByTestId('group-panel')).toBeTruthy();
    expect(screen.queryByTestId('route-panel')).toBeNull();
    expect(screen.getByTestId('models-tab-catalogue')).toBeTruthy();
  });
});
