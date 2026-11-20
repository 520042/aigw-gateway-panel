// @vitest-environment jsdom
// The route editor has to show what the gateway will actually do: an ordered
// chain, not just the first target. These pin the three behaviours that are easy
// to get wrong — displaying the whole chain, sending the whole chain, and
// refusing to add a duplicate target (which the backend rejects outright).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { RoutePanel } from '../src/pages/sources/RoutePanel';
import type { ModelRoute, Source } from '../src/lib/types';
import { api } from '../src/lib/api';

const source = (id: string, name: string, models: string[]): Source => ({
  id, name, plugin_id: 'openai-compatible', base_url: 'https://example.test', models,
  enabled: true, auth_kind: 'bearer', has_secret: true, is_demo: false,
  allow_private: false, status: 'ok', last_error: null,
  updated_at: 1735689600000,
});

const sourceA = source('src_a', '主账号', ['gpt-4o']);
const sourceB = source('src_b', '备用账号', ['gpt-4o', 'gpt-4o-mini']);

const chainRoute: ModelRoute = {
  alias: 'main', source_id: 'src_a', model: 'gpt-4o', last_used_at: null,
  targets: [
    { source_id: 'src_a', model: 'gpt-4o' },
    { source_id: 'src_b', model: 'gpt-4o' },
  ],
};

const storage = () => {
  const values = new Map<string, string>();
  return {
    getItem: (name: string) => values.get(name) ?? null,
    setItem: (name: string, value: string) => values.set(name, value),
    removeItem: (name: string) => values.delete(name),
    clear: () => values.clear(),
  };
};

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <PreferencesProvider><RoutePanel /></PreferencesProvider>
    </QueryClientProvider>,
  );
}

/** The panel is folded by default, so reveal it before asserting on its content. */
async function openPanel() {
  fireEvent.click(await screen.findByTestId('route-toggle'));
  return screen.findByTestId('route-body');
}

beforeEach(() => {
  Object.defineProperty(window, 'localStorage', { configurable: true, value: storage() });
  Object.defineProperty(window, 'sessionStorage', { configurable: true, value: storage() });
  vi.spyOn(window, 'confirm').mockReturnValue(true);
  vi.spyOn(api, 'sources').mockResolvedValue([sourceA, sourceB]);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('route chain editor', () => {
  it('shows every target in the chain, not just the primary one', async () => {
    vi.spyOn(api, 'routes').mockResolvedValue([chainRoute]);
    mount();
    await openPanel();
    const chain = await screen.findByTestId('route-chain-main');
    // Both targets are visible; a single-target view would show only 主账号.
    expect(within(chain).getByText(/主账号/)).toBeTruthy();
    expect(within(chain).getByText(/备用账号/)).toBeTruthy();
  });

  it('sends the whole chain, in the reordered order', async () => {
    vi.spyOn(api, 'routes').mockResolvedValue([chainRoute]);
    const save = vi.spyOn(api, 'saveRouteChain').mockResolvedValue(chainRoute);
    mount();
    await openPanel();
    fireEvent.click(await screen.findByTestId('route-edit-main'));
    // Move the fallback up; the primary must become the second entry, not vanish.
    const chain = screen.getByTestId('route-chain-main');
    fireEvent.click(within(chain).getAllByLabelText('上移')[1]);
    fireEvent.click(screen.getByTestId('route-chain-save-main'));
    await waitFor(() => expect(save).toHaveBeenCalledTimes(1));
    expect(save.mock.calls[0][0]).toEqual({
      alias: 'main',
      targets: [
        { source_id: 'src_b', model: 'gpt-4o' },
        { source_id: 'src_a', model: 'gpt-4o' },
      ],
    });
  });

  it('refuses a duplicate target, which the backend would reject anyway', async () => {
    vi.spyOn(api, 'routes').mockResolvedValue([chainRoute]);
    mount();
    await openPanel();
    fireEvent.click(await screen.findByTestId('route-edit-main'));
    const [sourceSelect, modelSelect] = screen.getAllByRole('combobox') as HTMLSelectElement[];
    fireEvent.change(sourceSelect, { target: { value: 'src_a' } });
    fireEvent.change(modelSelect, { target: { value: 'gpt-4o' } });
    // src_a/gpt-4o is already the primary target, so adding it again is refused
    // here rather than by a 400 after the click.
    expect((screen.getByTestId('route-add-main') as HTMLButtonElement).disabled).toBe(true);
  });

  it('removing the last fallback leaves a single-target chain that still saves', async () => {
    vi.spyOn(api, 'routes').mockResolvedValue([chainRoute]);
    const save = vi.spyOn(api, 'saveRouteChain').mockResolvedValue({ ...chainRoute, targets: [chainRoute.targets[0]] });
    mount();
    await openPanel();
    fireEvent.click(await screen.findByTestId('route-edit-main'));
    const chain = screen.getByTestId('route-chain-main');
    fireEvent.click(within(chain).getAllByLabelText('移除备选目标')[1]);
    fireEvent.click(screen.getByTestId('route-chain-save-main'));
    await waitFor(() => expect(save).toHaveBeenCalledTimes(1));
    expect(save.mock.calls[0][0].targets).toEqual([{ source_id: 'src_a', model: 'gpt-4o' }]);
  });

  it('cancelling an edit discards the draft instead of showing it as saved', async () => {
    vi.spyOn(api, 'routes').mockResolvedValue([chainRoute]);
    mount();
    await openPanel();
    fireEvent.click(await screen.findByTestId('route-edit-main'));
    const chain = screen.getByTestId('route-chain-main');
    fireEvent.click(within(chain).getAllByLabelText('移除备选目标')[1]);
    fireEvent.click(screen.getByText('取消'));
    // Back to the saved chain: both targets present, no editor open.
    const restored = screen.getByTestId('route-chain-main');
    expect(within(restored).getByText(/备用账号/)).toBeTruthy();
    expect(screen.getByTestId('route-edit-main')).toBeTruthy();
  });
});
