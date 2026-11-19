// @vitest-environment jsdom
//
// The overview answers "what is the gateway doing", so its tests are about the
// two things that can mislead: numbers taken from the wrong place, and a page
// that quietly shows zero when a query failed.
//
// The detailed request table used to be rendered here too. It is deliberately
// gone — the history page owns it — and one test below pins that, because the
// overlap is exactly what made the page confusing.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { OverviewPage } from '../src/pages/Overview';
import { api } from '../src/lib/api';
import type { AccessKey, Health, Insights, Source } from '../src/lib/types';

beforeEach(() => {
  vi.spyOn(api, 'verification').mockResolvedValue({
    settings: { enabled: false, models: [] }, revision: 1, checks: [], batches: [],
    automatic_attempts_today: 0, daily_limit: 20,
  });
  const values = new Map<string, string>();
  const storage = {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => values.set(key, value),
    removeItem: (key: string) => values.delete(key),
    clear: () => values.clear(),
  };
  Object.defineProperty(window, 'localStorage', { configurable: true, value: storage });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

function mount() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <PreferencesProvider><OverviewPage /></PreferencesProvider>
    </QueryClientProvider>,
  );
}

const health: Health = {
  version: '0.2.0', mode: 'local', database: 'sqlite', encryption: 'aes',
  sources: 2, enabled_sources: 1, requests: 7, plugins: 2, skipped_plugins: 0,
  admin_auth_required: true, data_auth_required: true, limitations: [],
};
const source = (overrides: Partial<Source>): Source => ({
  id: 'one', name: 'Alpha API', base_url: 'https://alpha.example/v1', auth_kind: 'none',
  plugin_id: 'openai-compatible', enabled: true, allow_private: false, is_demo: false,
  models: ['model-a'], has_secret: false, status: 'verified', last_error: null, updated_at: 0,
  ...overrides,
});
const key: AccessKey = { id: 'key_1', label: 'agent', prefix: 'gwk_abc', enabled: true, created_at: 0 };

const insights = (overrides: Partial<Insights> = {}): Insights => {
  const now = 1_700_000_000_000;
  return {
    window: { seconds: 86400, since: now - 86_400_000, until: now },
    coverage: { complete: true, oldest_retained: now - 86_400_000, rows: 2 },
    models: [{
      model: 'model-a', calls: 2, succeeded: 1, failed: 1, cancelled: 0,
      average_ms: 150, slowest_ms: 200, first_at: now - 3_000, last_at: now - 1_000,
      in_flight: 0, peak_in_flight: 2,
    }],
    calls: [
      { model: 'model-a', source_id: 'one', status: 'success', status_code: 200, duration_ms: 200, ttfb_ms: 90, created_at: now - 1_000 },
      { model: 'model-a', source_id: 'one', status: 'error', status_code: 500, duration_ms: 100, ttfb_ms: 40, created_at: now - 2_000 },
    ],
    totals: { calls: 2, succeeded: 1, failed: 1, cancelled: 0 },
    real_successes: 1,
    ...overrides,
  };
};

describe('overview', () => {
  it('counts only enabled sources, their models and enabled keys', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'sources').mockResolvedValue([
      source({ id: 'one', models: ['model-a', 'model-b'] }),
      source({ id: 'two', name: 'Beta API', enabled: false }),
    ]);
    vi.spyOn(api, 'keys').mockResolvedValue([key, { ...key, id: 'key_2', enabled: false }]);
    vi.spyOn(api, 'insights').mockResolvedValue(insights());
    mount();
    // Disabled sources must not inflate either counter: one source is enabled
    // with two models, so the figures are 1 and 2, not 2 and 3.
    await waitFor(() => expect(screen.getByText('已启用上游').parentElement?.textContent).toContain('1'));
    expect(screen.getByText('已配置模型路由').parentElement?.textContent).toContain('2');
    expect(screen.getByText('有效密钥').parentElement?.textContent).toContain('1');
    // The request total comes from health, not from the (possibly truncated) list.
    expect(screen.getByText('保留请求记录').parentElement?.textContent).toContain('7');
  });

  it('no longer renders per-request detail rows — that is the history page', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'sources').mockResolvedValue([source({})]);
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    vi.spyOn(api, 'insights').mockResolvedValue(insights());
    mount();
    // Wait for a bar rather than the panel: the panel exists from the first
    // render, so awaiting it would race the query and assert against the
    // loading state.
    await screen.findAllByTestId('pipeline-bar');
    // Request ids are the tell: the history table renders one per row, and the
    // overview must not.
    expect(document.querySelector('.activity-table')).toBeNull();
    expect(screen.queryByText(/^req_/)).toBeNull();
    // The pipeline shows shape instead: one bar per call in the window.
    expect(screen.getAllByTestId('pipeline-bar')).toHaveLength(2);
  });

  it('reports live occupancy from the process, and never invents a capacity', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'sources').mockResolvedValue([source({})]);
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    const live = insights();
    live.models[0].in_flight = 3;
    live.models[0].peak_in_flight = 5;
    vi.spyOn(api, 'insights').mockResolvedValue(live);
    mount();
    const row = await screen.findByTestId('occupancy-model-a');
    expect(within(row).getByTestId('occupancy-live-model-a').textContent).toBe('3');
    // The peak is shown as its own measured figure. A "3/5" style capacity is
    // exactly what this must not become, since no per-model limit exists.
    expect(within(row).getByText('峰值并发').parentElement?.textContent).toContain('5');
    // No "3/5" anywhere in the measured figures. Scoped to the stats list on
    // purpose: a date such as 01/01 also matches a bare `\d+/\d+`, and it is not
    // a capacity claim.
    const stats = row.querySelector('.occupancy-stats')!;
    expect(stats.textContent).not.toMatch(/\d+\s*\/\s*\d+/);
  });

  it('lists the busiest models and offers the rest, instead of growing without bound', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'sources').mockResolvedValue([source({})]);
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    const many = insights({
      models: Array.from({ length: 10 }, (_, index) => ({
        model: `model-${index}`, calls: 10 - index, succeeded: 10 - index, failed: 0, cancelled: 0,
        average_ms: 100, slowest_ms: 200, first_at: 1, last_at: 2, in_flight: 0, peak_in_flight: 10 - index,
      })),
    });
    vi.spyOn(api, 'insights').mockResolvedValue(many);
    mount();
    await screen.findAllByTestId('pipeline-bar');
    // Six rows, not ten: the tail is one click away rather than a screen of
    // scrolling that left the neighbouring column half empty.
    expect(document.querySelectorAll('.occupancy-row')).toHaveLength(6);
    fireEvent.click(screen.getByTestId('occupancy-show-all'));
    expect(document.querySelectorAll('.occupancy-row')).toHaveLength(10);
  });

  it('warns only when the window is genuinely truncated', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'sources').mockResolvedValue([source({})]);
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    vi.spyOn(api, 'insights').mockResolvedValue(insights());
    mount();
    await screen.findAllByTestId('pipeline-bar');
    // Complete coverage: a quiet gateway must not be told its history is missing.
    expect(screen.queryByTestId('coverage-warning')).toBeNull();
    cleanup();

    const trimmed = insights({ coverage: { complete: false, oldest_retained: 1, rows: 40 } });
    vi.spyOn(api, 'insights').mockResolvedValue(trimmed);
    mount();
    expect(await screen.findByTestId('coverage-warning')).toBeTruthy();
  });

  it('switching the window refetches with that window, driving both panels', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'sources').mockResolvedValue([source({})]);
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    const request = vi.spyOn(api, 'insights').mockResolvedValue(insights());
    mount();
    await screen.findAllByTestId('pipeline-bar');
    expect(request.mock.calls[0][0]).toBe('24h');
    fireEvent.click(screen.getByTestId('window-7d'));
    // One window drives pipeline and occupancy together; two fetches with
    // different windows would render two different periods side by side.
    await waitFor(() => expect(request.mock.calls.some(call => call[0] === '7d')).toBe(true));
    expect(screen.getAllByTestId('pipeline-bar')).toHaveLength(2);
  });

  it('advances the onboarding steps only as each prerequisite is really met', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    // A demo source is not the operator's own upstream, so it must not tick step 1.
    vi.spyOn(api, 'sources').mockResolvedValue([source({ is_demo: true })]);
    vi.spyOn(api, 'keys').mockResolvedValue([]);
    vi.spyOn(api, 'insights').mockResolvedValue(insights({
      models: [], calls: [], totals: { calls: 0, succeeded: 0, failed: 0, cancelled: 0 },
      real_successes: 0,
    }));
    mount();
    const setup = (await screen.findByRole('heading', { name: '快速接入' })).closest('section')!;
    await waitFor(() => expect(within(setup).getByText('0 / 3')).toBeTruthy());
    cleanup();

    // Own source plus an enabled key, but the only successful call came from a
    // demo source: step 2 is a real call through the gateway, so it stays open.
    vi.spyOn(api, 'sources').mockResolvedValue([
      source({ id: 'real' }),
      source({ id: 'demo', is_demo: true }),
    ]);
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    vi.spyOn(api, 'insights').mockResolvedValue(insights({
      models: [{
        model: 'demo-chat', calls: 1, succeeded: 1, failed: 0, cancelled: 0,
        average_ms: 10, slowest_ms: 10, first_at: 1, last_at: 1, in_flight: 0, peak_in_flight: 1,
      }],
      // The success went to the demo source, so the backend counts zero real
      // successes. The page must not infer it from `models[].succeeded`: the
      // aggregate has no source id, so that inference is exactly how a mock call
      // once ticked the "real call" step.
      real_successes: 0,
    }));
    mount();
    const partial = (await screen.findByRole('heading', { name: '快速接入' })).closest('section')!;
    // Sources and key are satisfied; the demo-only success must not tick step 2,
    // so the count stops at two. `findByText` rather than `waitFor` because the
    // panels now resolve at different times and the badge settles late.
    expect(await within(partial).findByText('2 / 3')).toBeTruthy();
    // The tick marks are announced, not just drawn, so the state is readable.
    expect(within(partial).getAllByLabelText('已完成')).toHaveLength(2);
  });

  it('shows a failing query instead of pretending the numbers are zero', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'sources').mockRejectedValue(new Error('boom'));
    vi.spyOn(api, 'keys').mockResolvedValue([]);
    vi.spyOn(api, 'insights').mockResolvedValue(insights());
    mount();
    // The failure has to surface: a page that quietly renders 0 for a broken
    // query would look like a working gateway with nothing configured. All of
    // them are collected because the status icons also carry `role="alert"`,
    // and a single-match query would fail on the icon rather than the message.
    const alerts = await screen.findAllByRole('alert');
    expect(alerts.some(alert => alert.textContent?.trim())).toBe(true);
    // And the affected counter shows an explicit unknown marker, not a zero.
    expect(screen.getByText('已启用上游').parentElement?.textContent).toContain('—');
  });

  it('refreshes every query from the page header', async () => {
    const h = vi.spyOn(api, 'health').mockResolvedValue(health);
    const s = vi.spyOn(api, 'sources').mockResolvedValue([source({})]);
    const k = vi.spyOn(api, 'keys').mockResolvedValue([key]);
    const i = vi.spyOn(api, 'insights').mockResolvedValue(insights());
    mount();
    // Wait for the first load to settle: the button is disabled while fetching,
    // and a click on a disabled button would silently do nothing.
    const button = screen.getByRole('button', { name: '刷新' });
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(button);
    // Every source of truth is re-read; refreshing only one would leave the page
    // showing a mix of old and new data.
    await waitFor(() => {
      expect(h.mock.calls.length).toBeGreaterThan(1);
      expect(s.mock.calls.length).toBeGreaterThan(1);
      expect(k.mock.calls.length).toBeGreaterThan(1);
      expect(i.mock.calls.length).toBeGreaterThan(1);
    });
  });
});
