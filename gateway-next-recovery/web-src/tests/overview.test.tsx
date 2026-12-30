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
import type { AccessKey, AllowanceOutlook, Health, Insights, ProviderConnection } from '../src/lib/types';

beforeEach(() => {
  vi.spyOn(api, 'allowances').mockResolvedValue(outlook());
  // The price line asks for coverage on mount; an unstubbed fetch in jsdom would
  // surface as a network error rather than a missing price.
  vi.spyOn(api, 'priceSummary').mockResolvedValue({ rows: 0, fetched_at: null, source: null });
  vi.spyOn(api, 'providerConnectionSummary').mockResolvedValue({ connections: [
    { connection_id: 'pc_one', models: 2, last_synced_at: 1 },
    { connection_id: 'pc_two', models: 9, last_synced_at: 1 },
  ] });
  vi.spyOn(api, 'providerConnectionModels').mockResolvedValue([]);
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

const outlook = (overrides: Partial<AllowanceOutlook> = {}): AllowanceOutlook => ({
  generated_at: 1_700_000_000_000,
  retention_hours: 336,
  window_hours: 168,
  connections: [],
  ...overrides,
});

const health: Health = {
  version: '0.2.0', mode: 'local', database: 'sqlite', encryption: 'aes',
  connections: 2, enabled_connections: 1, legacy_sources_retired: true,
  requests: 7, plugins: 2, skipped_plugins: 0,
  admin_auth_required: true, data_auth_required: true, limitations: [],
};
const connection = (overrides: Partial<ProviderConnection>): ProviderConnection => ({
  id: 'pc_one', provider_id: 'alpha', display_name: 'Alpha API', site: null,
  implementation_kind: 'first_party', implementation_id: 'openai-compatible',
  package_name: null, package_version: null, package_sha256: null,
  execution_fingerprint: null, base_url: 'https://alpha.example/v1', allow_private: false,
  auth_kind: 'none', credential_ref: null, capabilities: ['chat', 'models'], checkin_enabled: true,
  enabled: true, status: 'ready', last_error: null, revision: 1, created_at: 0, updated_at: 0,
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
      prompt_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, cache_hit_rate: null, cost_usd: 0, priced_calls: 0,
      output_tps: null,
      largest_prompt: 0,
      context_window: null,
      context_used_pct: null,
    }],
    agents: [],
    calls: [
      { model: 'model-a', source_id: 'one', status: 'success', status_code: 200, duration_ms: 200, ttfb_ms: 90, created_at: now - 1_000 },
      { model: 'model-a', source_id: 'one', status: 'error', status_code: 500, duration_ms: 100, ttfb_ms: 40, created_at: now - 2_000 },
    ],
    totals: {
      calls: 2, succeeded: 1, failed: 1, cancelled: 0,
      prompt_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, cache_hit_rate: null, cost_usd: 0, priced_calls: 0,
      output_tps: null,
    },
    real_successes: 1,
    ...overrides,
  };
};

describe('overview', () => {
  it('counts only enabled connections, their models and enabled keys', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'providerConnections').mockResolvedValue([
      connection({ id: 'pc_one' }),
      connection({ id: 'pc_two', display_name: 'Beta API', enabled: false }),
    ]);
    vi.spyOn(api, 'keys').mockResolvedValue([key, { ...key, id: 'key_2', enabled: false }]);
    vi.spyOn(api, 'insights').mockResolvedValue(insights());
    mount();
    // Disabled connections must not inflate either counter: one connection is enabled
    // with two models, so the figures are 1 and 2, not 2 and 3.
    await waitFor(() => expect(screen.getByText('已启用连接').parentElement?.textContent).toContain('1'));
    await waitFor(() => expect(screen.getByText('已配置模型路由').parentElement?.querySelector('strong')?.textContent).toBe('2'));
    expect(screen.getByText('有效密钥').parentElement?.textContent).toContain('1');
    // The request total comes from health, not from the (possibly truncated) list.
    expect(screen.getByText('保留请求记录').parentElement?.textContent).toContain('7');
    expect(api.providerConnectionSummary).toHaveBeenCalledTimes(1);
    expect(api.providerConnectionModels).not.toHaveBeenCalled();
  });

  it('does not turn an incomplete model summary into a zero count', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    vi.spyOn(api, 'insights').mockResolvedValue(insights());
    vi.mocked(api.providerConnectionSummary).mockResolvedValue({ connections: [] });
    mount();
    await waitFor(() => expect(screen.getByText('已启用连接').parentElement?.querySelector('strong')?.textContent).toBe('1'));
    expect(screen.getByText('已配置模型路由').parentElement?.querySelector('strong')?.textContent).toBe('—');
    expect(api.providerConnectionModels).not.toHaveBeenCalled();
  });

  it('states a failed model summary in place and retries only it', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    vi.spyOn(api, 'insights').mockResolvedValue(insights());
    vi.mocked(api.providerConnectionSummary)
      .mockRejectedValueOnce(new Error('summary backend down'))
      .mockResolvedValue({ connections: [{ connection_id: 'pc_one', models: 2, last_synced_at: 1 }] });
    mount();
    // The card keeps "—": unknown is the honest value when the summary failed.
    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('操作未完成');
    expect(screen.getByText('已配置模型路由').parentElement?.querySelector('strong')?.textContent).toBe('—');
    fireEvent.click(within(alert).getByRole('button', { name: '重试' }));
    await waitFor(() => expect(api.providerConnectionSummary).toHaveBeenCalledTimes(2));
    // Once the retry answers, the number appears and the notice goes away.
    await waitFor(() => expect(screen.getByText('已配置模型路由').parentElement?.querySelector('strong')?.textContent).toBe('2'));
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('no longer renders per-request detail rows — that is the history page', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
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
    vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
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

  it('shows how full the context window got, and a dash when no window is known', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    const withWindow = insights();
    withWindow.models[0].largest_prompt = 250;
    withWindow.models[0].context_window = 1000;
    withWindow.models[0].context_used_pct = 25;
    vi.spyOn(api, 'insights').mockResolvedValue(withWindow);
    mount();
    const row = await screen.findByTestId('occupancy-model-a');
    const cell = within(row).getByTestId('occupancy-context-model-a');
    expect(cell.textContent).toBe('25.0%');
    // The raw figures stay in the tooltip: the stat itself is one short number.
    expect(cell.getAttribute('title')).toContain('250');
    expect(cell.getAttribute('title')).toContain('1,000');
  });

  it('lists the busiest models and offers the rest, instead of growing without bound', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    const many = insights({
      models: Array.from({ length: 10 }, (_, index) => ({
        model: `model-${index}`, calls: 10 - index, succeeded: 10 - index, failed: 0, cancelled: 0,
        average_ms: 100, slowest_ms: 200, first_at: 1, last_at: 2, in_flight: 0, peak_in_flight: 10 - index,
        prompt_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, cache_hit_rate: null, cost_usd: 0, priced_calls: 0,
        output_tps: null,
        largest_prompt: 0,
        context_window: null,
        context_used_pct: null,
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
    vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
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
    vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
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
    vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({ enabled: false })]);
    vi.spyOn(api, 'keys').mockResolvedValue([]);
    vi.spyOn(api, 'insights').mockResolvedValue(insights({
      models: [], calls: [], totals: {
        calls: 0, succeeded: 0, failed: 0, cancelled: 0,
        prompt_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, cache_hit_rate: null, cost_usd: 0, priced_calls: 0,
        output_tps: null,
      },
      real_successes: 0,
    }));
    mount();
    const setup = (await screen.findByRole('heading', { name: '快速接入' })).closest('section')!;
    await waitFor(() => expect(within(setup).getByText('0 / 3')).toBeTruthy());
    cleanup();

    // Own source plus an enabled key, but the only successful call came from a
    // demo source: step 2 is a real call through the gateway, so it stays open.
    vi.spyOn(api, 'providerConnections').mockResolvedValue([
      connection({ id: 'pc_real' }),
      connection({ id: 'pc_demo', enabled: false }),
    ]);
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    vi.spyOn(api, 'insights').mockResolvedValue(insights({
      models: [{
        model: 'demo-chat', calls: 1, succeeded: 1, failed: 0, cancelled: 0,
        average_ms: 10, slowest_ms: 10, first_at: 1, last_at: 1, in_flight: 0, peak_in_flight: 1,
        prompt_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, cache_hit_rate: null, cost_usd: 0, priced_calls: 0,
        output_tps: null,
        largest_prompt: 0,
        context_window: null,
        context_used_pct: null,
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
    vi.spyOn(api, 'providerConnections').mockRejectedValue(new Error('boom'));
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
    expect(screen.getByText('已启用连接').parentElement?.textContent).toContain('—');
  });

  it('refreshes every query from the page header', async () => {
    const h = vi.spyOn(api, 'health').mockResolvedValue(health);
    const s = vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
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

describe('allowance outlook', () => {
  const row = (overrides: Partial<AllowanceOutlook['connections'][number]> = {}) => ({
    connection_id: 'pc_a', display_name: 'Lane a', provenance: 'package',
    read_at: 1_700_000_000_000, known: true, spent: false, left_share: 0.9,
    expires_at: 1_700_300_000_000, hours_to_expiry: 72, warning: null,
    burn: null, history: [], ...overrides,
  });

  it('flags an allowance that will lapse with most of it unspent', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    vi.spyOn(api, 'insights').mockResolvedValue(insights());
    vi.spyOn(api, 'allowances').mockResolvedValue(outlook({
      connections: [row({ warning: 'unused_before_expiry' })],
    }));
    mount();
    // The panel renders its loading state first, so wait for the row itself.
    await screen.findByTestId('allowance-pc_a');
    const panel = screen.getByTestId('allowance-panel');
    expect(panel.textContent).toContain('大部分会作废');
    expect(panel.textContent).toContain('剩余 90%');
  });

  it('draws the trend from hourly points', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    vi.spyOn(api, 'insights').mockResolvedValue(insights());
    vi.spyOn(api, 'allowances').mockResolvedValue(outlook({
      connections: [row({
        history: [{ hour: 1, left_share: 0.95 }, { hour: 2, left_share: 0.9 }],
        burn: { rate_per_hour: 0.02, hours_left: 45, samples: 8, since: 1 },
      })],
    }));
    mount();
    await screen.findByTestId('allowance-pc_a');
    const panel = screen.getByTestId('allowance-panel');
    // One path means one drawn line; the estimate is labelled as an estimate.
    expect(panel.querySelectorAll('svg.allowance-spark path').length).toBe(1);
    expect(panel.textContent).toContain('估算');
    expect(panel.textContent).toContain('8 小时');
  });

  it('does not draw a line from a single point', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    vi.spyOn(api, 'insights').mockResolvedValue(insights());
    vi.spyOn(api, 'allowances').mockResolvedValue(outlook({
      connections: [row({ history: [{ hour: 1, left_share: 0.9 }] })],
    }));
    mount();
    await screen.findByTestId('allowance-pc_a');
    const panel = screen.getByTestId('allowance-panel');
    // A single dot would read as a flat line, which is a different claim.
    expect(panel.querySelectorAll('svg.allowance-spark path').length).toBe(0);
  });

  it('says nothing can be read instead of claiming everything is healthy', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    vi.spyOn(api, 'insights').mockResolvedValue(insights());
    vi.spyOn(api, 'allowances').mockResolvedValue(outlook({
      connections: [row({ known: false, provenance: 'none', left_share: null, expires_at: null, hours_to_expiry: null })],
    }));
    mount();
    await screen.findByText('没有能上报额度的来源');
    const panel = screen.getByTestId('allowance-panel');
    expect(panel.textContent).not.toContain('没有即将到期');
  });

  it('says a vendor without a deadline reported none', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    vi.spyOn(api, 'insights').mockResolvedValue(insights());
    vi.spyOn(api, 'allowances').mockResolvedValue(outlook({
      connections: [row({ expires_at: null, hours_to_expiry: null })],
    }));
    mount();
    await screen.findByTestId('allowance-pc_a');
    const panel = screen.getByTestId('allowance-panel');
    // Absence of a deadline is not "expires never".
    expect(panel.textContent).toContain('平台没有提供到期时间');
  });
});

it('shows a cache hit rate only when a source reported one, with its numbers', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health);
  vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
  vi.spyOn(api, 'keys').mockResolvedValue([key]);
  const reported = insights();
  reported.totals = {
    ...reported.totals, prompt_tokens: 200, cache_read_tokens: 70, cache_write_tokens: 10,
    cache_hit_rate: 0.35,
  };
  vi.spyOn(api, 'insights').mockResolvedValue(reported);
  mount();
  const summary = await screen.findByTestId('cache-summary');
  // The rate and the tokens behind it: a percentage alone cannot be checked.
  expect(summary.textContent).toContain('35%');
  expect(summary.textContent).toContain('70');
  expect(summary.textContent).toContain('200');
});

it('does not render 0% when nobody reported a cache', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health);
  vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
  vi.spyOn(api, 'keys').mockResolvedValue([key]);
  vi.spyOn(api, 'insights').mockResolvedValue(insights());
  mount();
  await screen.findAllByTestId('pipeline-bar');
  expect(screen.queryByTestId('cache-summary')).toBeNull();
});

it('breaks traffic down by caller label and keeps unnamed traffic visible', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health);
  vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
  vi.spyOn(api, 'keys').mockResolvedValue([key]);
  const byAgent = insights({
    agents: [
      { agent: 'zcode', calls: 3, succeeded: 2, failed: 1, cancelled: 0, input_tokens: 30, output_tokens: 6, cache_read_tokens: 12, cost_usd: 0.003, priced_calls: 3, last_at: 1 },
      { agent: 'claude-code', calls: 2, succeeded: 2, failed: 0, cancelled: 0, input_tokens: 20, output_tokens: 4, cache_read_tokens: 0, cost_usd: 0, priced_calls: 0, last_at: 1 },
      { agent: null, calls: 1, succeeded: 1, failed: 0, cancelled: 0, input_tokens: 10, output_tokens: 2, cache_read_tokens: 0, cost_usd: 0, priced_calls: 0, last_at: 1 },
    ],
  });
  vi.spyOn(api, 'insights').mockResolvedValue(byAgent);
  mount();
  const zcode = await screen.findByTestId('agent-zcode');
  expect(zcode.textContent).toContain('3 次调用');
  // A failure count is stated, not left to be inferred from a rate.
  expect(zcode.textContent).toContain('失败 1');
  expect(within(zcode).getByText('zcode')).toBeTruthy();
  // The unnamed row is present so the breakdown adds up to the totals.
  expect((await screen.findByTestId('agent-unnamed')).textContent).toContain('未标注');
  // Spend per caller: who is costing what, not just who is busy.
  expect((await screen.findByTestId('agent-cost-zcode')).textContent).toContain('0.003');
});

it('says nothing was labeled in one line instead of showing one grey row', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health);
  vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
  vi.spyOn(api, 'keys').mockResolvedValue([key]);
  vi.spyOn(api, 'insights').mockResolvedValue(insights({
    agents: [{ agent: null, calls: 4, succeeded: 4, failed: 0, cancelled: 0, input_tokens: 40, output_tokens: 8, cache_read_tokens: 0, cost_usd: 0, priced_calls: 0, last_at: 1 }],
  }));
  mount();
  expect((await screen.findByTestId('agent-unnamed-only')).textContent).toContain('都没有带 X-Magpie-Agent');
});

it('renders no caller panel for an empty window', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health);
  vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
  vi.spyOn(api, 'keys').mockResolvedValue([key]);
  vi.spyOn(api, 'insights').mockResolvedValue(insights());
  mount();
  await screen.findAllByTestId('pipeline-bar');
  expect(screen.queryByTestId('agent-panel')).toBeNull();
});

it('states the cost with how much of the window was priced', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health);
  vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
  vi.spyOn(api, 'keys').mockResolvedValue([key]);
  const priced = insights();
  priced.totals = { ...priced.totals, cost_usd: 0.0123, priced_calls: 2, calls: 3 };
  vi.spyOn(api, 'insights').mockResolvedValue(priced);
  mount();
  const line = await screen.findByTestId('cost-summary');
  // The amount and its coverage: a sum over two of three calls is a floor, and
  // the sentence says so instead of presenting it as the bill.
  expect(line.textContent).toContain('0.0123');
  expect(line.textContent).toContain('2/3');
  // A catalogue price is in use while the public list is missing: the import
  // entry says exactly that instead of "cost cannot be computed".
  expect((await screen.findByTestId('price-import')).textContent).toContain('未导入公共价目');
});

it('offers the price import when nothing is priced, and reports what it imported', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health);
  vi.spyOn(api, 'providerConnections').mockResolvedValue([connection({})]);
  vi.spyOn(api, 'keys').mockResolvedValue([key]);
  vi.spyOn(api, 'insights').mockResolvedValue(insights({ models: [], calls: [] }));
  const refresh = vi.spyOn(api, 'refreshPrices').mockResolvedValue({
    rows: 9467, providers: 327, models: 1200, fetched_at: 1, source: 'https://models.dev/api.json',
  });
  mount();
  const block = await screen.findByTestId('price-import');
  expect(block.textContent).toContain('未导入价目');
  fireEvent.click(within(block).getByRole('button', { name: /models\.dev/ }));
  await waitFor(() => expect(refresh).toHaveBeenCalledTimes(1));
  expect((await screen.findByTestId('price-imported')).textContent).toContain('9467');
});
