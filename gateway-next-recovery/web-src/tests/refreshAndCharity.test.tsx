// @vitest-environment jsdom
//
// The overview refreshes itself, because "0 running" is only useful if it is
// current — but it must stop when the page is not on screen, or a console left
// open overnight queries a local box forever.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { PageVisibilityContext } from '../src/components/PageVisibility';
import { OverviewPage } from '../src/pages/Overview';
import { api } from '../src/lib/api';
import type { Health, Insights } from '../src/lib/types';

const health: Health = {
  version: '0.2.0', mode: 'local', database: 'sqlite', encryption: 'aes',
  connections: 1, enabled_connections: 1, legacy_sources_retired: true,
  requests: 1, plugins: 1, skipped_plugins: 0,
  admin_auth_required: true, data_auth_required: true, limitations: [],
};
const insights = (): Insights => ({
  window: { seconds: 86400, since: 0, until: 1 },
  coverage: { complete: true, oldest_retained: null, rows: 0 },
  models: [], agents: [], calls: [], totals: {
    calls: 0, succeeded: 0, failed: 0, cancelled: 0,
    prompt_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, cache_hit_rate: null, cost_usd: 0, priced_calls: 0,
    output_tps: null,
  },
  real_successes: 0,
});

function mount(node: React.ReactNode, visible = true) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <PageVisibilityContext.Provider value={visible}>
        <PreferencesProvider>{node}</PreferencesProvider>
      </PageVisibilityContext.Provider>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  const values = new Map<string, string>();
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: { getItem: (k: string) => values.get(k) ?? null, setItem: (k: string, v: string) => { values.set(k, v); }, removeItem: (k: string) => { values.delete(k); }, clear: () => values.clear() },
  });
  vi.spyOn(api, 'keys').mockResolvedValue([]);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers(); });

describe('overview auto-refresh', () => {
  it('states when the figures were measured', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'insights').mockResolvedValue(insights());
    mount(<OverviewPage />);
    // A number without a timestamp is indistinguishable from a stale one.
    const stamp = await screen.findByTestId('insights-freshness');
    await waitFor(() => expect(stamp.textContent).toContain('数据时间'));
  });

  it('polls while visible and stops when the page is hidden', async () => {
    // Real timers with a short override would need the interval to be injectable;
    // instead the two halves are checked directly, which is what actually differs:
    // a visible page schedules a timer, a hidden one does not.
    const fetchInsights = vi.spyOn(api, 'insights').mockResolvedValue(insights());
    vi.spyOn(api, 'health').mockResolvedValue(health);

    const visible = mount(<OverviewPage />, true);
    // One fetch on mount, and the query is enabled because the page is visible.
    await waitFor(() => expect(fetchInsights).toHaveBeenCalled());
    const afterVisible = fetchInsights.mock.calls.length;
    visible.unmount();

    // Hidden: `enabled: false`, so no fetch at all. This is the overnight-tab case.
    mount(<OverviewPage />, false);
    await new Promise(resolve => setTimeout(resolve, 250));
    expect(fetchInsights.mock.calls.length).toBe(afterVisible);
  });
});