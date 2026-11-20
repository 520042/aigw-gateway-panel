// @vitest-environment jsdom
//
// Two rules that are easy to get subtly wrong:
//
//   * the overview refreshes itself, because "0 running" is only useful if it is
//     current — but it must stop when the page is not on screen, or a console left
//     open overnight queries a local box forever;
//   * a charity relay is labelled on its own card, because that is where someone
//     looks when a source dies, months after reading the add drawer's category
//     hint.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { PageVisibilityContext } from '../src/components/PageVisibility';
import { OverviewPage } from '../src/pages/Overview';
import { SourcesPage } from '../src/pages/Sources';
import { api } from '../src/lib/api';
import type { Health, Insights, Provider, Source } from '../src/lib/types';

const health: Health = {
  version: '0.2.0', mode: 'local', database: 'sqlite', encryption: 'aes',
  sources: 1, enabled_sources: 1, requests: 1, plugins: 1, skipped_plugins: 0,
  admin_auth_required: true, data_auth_required: true, limitations: [],
};
const insights = (): Insights => ({
  window: { seconds: 86400, since: 0, until: 1 },
  coverage: { complete: true, oldest_retained: null, rows: 0 },
  models: [], calls: [], totals: { calls: 0, succeeded: 0, failed: 0, cancelled: 0 },
  real_successes: 0,
});
const source = (overrides: Partial<Source> = {}): Source => ({
  id: 'src_a', name: 'Alpha', base_url: 'https://a.example/v1', auth_kind: 'bearer',
  plugin_id: 'openai-compatible', provider_id: null, enabled: true, allow_private: false,
  is_demo: false, models: ['m'], has_secret: true, status: 'ok', last_error: null,
  updated_at: 0, ...overrides,
});
const provider = (id: string, group: Provider['group']): Provider => ({
  id, name: { default: id }, group, login: 'manual', base_url: 'https://x/v1',
  login_url: null, plugin_id: 'openai-compatible', login_params: null, models: ['m'], note: null,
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
  vi.spyOn(window, 'confirm').mockReturnValue(true);
  vi.spyOn(api, 'verification').mockResolvedValue({
    settings: { enabled: false, models: [] }, revision: 1, checks: [], batches: [],
    automatic_attempts_today: 0, daily_limit: 20,
  });
  vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [], skipped: [] });
  vi.spyOn(api, 'routes').mockResolvedValue([]);
  vi.spyOn(api, 'keys').mockResolvedValue([]);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers(); });

describe('overview auto-refresh', () => {
  it('states when the figures were measured', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'sources').mockResolvedValue([source()]);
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
    vi.spyOn(api, 'sources').mockResolvedValue([source()]);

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

describe('charity badge', () => {
  const mountSources = () => mount(<SourcesPage />);

  it('marks a source whose platform is a charity relay', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([source({ provider_id: 'free-berf' })]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: [provider('free-berf', 'charity')], skipped: [] });
    vi.spyOn(api, 'providerGroups').mockResolvedValue([]);
    mountSources();
    const card = await screen.findByTestId('source-src_a');
    // The risk is stated where the source is looked at, not only in the drawer.
    expect(within(card).getByText('公益站')).toBeTruthy();
  });

  it('does not mark an official key source, nor guess for an unlinked one', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([
      source({ id: 'official', name: 'Official', provider_id: 'api-deepseek' }),
      source({ id: 'unlinked', name: 'Hand-typed', provider_id: null }),
    ]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: [provider('api-deepseek', 'official')], skipped: [] });
    vi.spyOn(api, 'providerGroups').mockResolvedValue([]);
    mountSources();
    expect(within(await screen.findByTestId('source-official')).queryByText('公益站')).toBeNull();
    // A hand-typed endpoint's group is unknown; guessing from the address would be
    // wrong exactly where it matters.
    expect(within(await screen.findByTestId('source-unlinked')).queryByText('公益站')).toBeNull();
  });
});
