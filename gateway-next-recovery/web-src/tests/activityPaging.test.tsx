// @vitest-environment jsdom
//
// The history endpoint returns up to 200 records. On a phone the table collapses
// to one card per row, which made the page 21000px tall — thirteen screens before
// the footer, with the earliest rows unreachable. These pin the bound and the
// escape hatch.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { ActivityPage } from '../src/pages/Activity';
import { api } from '../src/lib/api';
import type { RequestRecord, Source } from '../src/lib/types';

const source: Source = {
  id: 's', name: 'Alpha', base_url: 'https://a.example/v1', auth_kind: 'none',
  plugin_id: 'openai-compatible', enabled: true, allow_private: false, is_demo: false,
  models: ['m'], has_secret: false, status: 'ok', last_error: null, updated_at: 0,
};

const many = (count: number): RequestRecord[] => Array.from({ length: count }, (_, index) => ({
  id: `req_${index}`, source_id: 's', model: 'm', key_id: null, status: 'success',
  status_code: 200, error_code: null, stream: false, ttfb_ms: 5, duration_ms: 10,
  usage: { input_tokens: 1, output_tokens: 1, total_tokens: 2 },
  created_at: 1_700_000_000_000 - index,
}));

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider><ActivityPage /></PreferencesProvider></QueryClientProvider>);
}

beforeEach(() => {
  const values = new Map<string, string>();
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: { getItem: (k: string) => values.get(k) ?? null, setItem: (k: string, v: string) => { values.set(k, v); }, removeItem: (k: string) => { values.delete(k); }, clear: () => values.clear() },
  });
  vi.spyOn(api, 'sources').mockResolvedValue([source]);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('activity paging', () => {
  it('renders a bounded first page and offers the rest', async () => {
    vi.spyOn(api, 'requests').mockResolvedValue(many(200));
    mount();
    await waitFor(() => expect(document.querySelectorAll('tbody tr').length).toBeGreaterThan(0));
    // Well short of 200: the point is that the page stops growing.
    const rendered = document.querySelectorAll('tbody tr').length;
    expect(rendered).toBeLessThan(200);
    const more = await screen.findByTestId('activity-show-all');
    // The button states how much is left rather than hiding the truncation.
    expect(more.textContent).toContain('200');
    fireEvent.click(more);
    await waitFor(() => expect(document.querySelectorAll('tbody tr').length).toBe(200));
  });

  it('shows everything when there is little, with no button', async () => {
    vi.spyOn(api, 'requests').mockResolvedValue(many(5));
    mount();
    await waitFor(() => expect(document.querySelectorAll('tbody tr').length).toBe(5));
    // Offering "show 0 more" would be noise.
    expect(screen.queryByTestId('activity-show-all')).toBeNull();
  });

  it('a new search collapses the list again instead of keeping it open', async () => {
    vi.spyOn(api, 'requests').mockResolvedValue(many(200));
    mount();
    fireEvent.click(await screen.findByTestId('activity-show-all'));
    await waitFor(() => expect(document.querySelectorAll('tbody tr').length).toBe(200));
    fireEvent.change(screen.getByLabelText('搜索请求 ID、模型或上游'), { target: { value: 'req_1' } });
    // Otherwise a previous "show all" leaves a differently-filtered list fully
    // expanded, which is not what the operator asked for.
    await waitFor(() => expect(screen.getByTestId('activity-show-all')).toBeTruthy());
  });
});
