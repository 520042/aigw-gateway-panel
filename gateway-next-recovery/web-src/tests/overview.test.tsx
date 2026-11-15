// @vitest-environment jsdom
//
// The overview page had no test at all: every check so far was a browser
// screenshot, which proves it rendered once but would not catch a regression.
// These cover the two things that actually change behaviour — the stat counters
// and the three-step onboarding state — plus the failure path, because a page
// that silently shows zeros when a query fails is worse than one that says so.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { OverviewPage } from '../src/pages/Overview';
import { api } from '../src/lib/api';
import type { AccessKey, Health, RequestRecord, Source } from '../src/lib/types';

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
const record = (overrides: Partial<RequestRecord>): RequestRecord => ({
  id: 'req_1', source_id: 'one', model: 'model-a', key_id: 'key_1', status: 'success',
  status_code: 200, error_code: null, stream: false, ttfb_ms: 10, duration_ms: 20,
  usage: { input_tokens: 1, output_tokens: 2, total_tokens: 3 }, created_at: 0,
  ...overrides,
});

describe('overview', () => {
  it('counts only enabled sources, their models and enabled keys', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'sources').mockResolvedValue([
      source({ id: 'one', models: ['model-a', 'model-b'] }),
      source({ id: 'two', name: 'Beta API', enabled: false }),
    ]);
    vi.spyOn(api, 'keys').mockResolvedValue([key, { ...key, id: 'key_2', enabled: false }]);
    vi.spyOn(api, 'requests').mockResolvedValue([]);
    mount();
    // Disabled sources must not inflate either counter: one source is enabled
    // with two models, so the figures are 1 and 2, not 2 and 3.
    await waitFor(() => expect(screen.getByText('已启用上游').parentElement?.textContent).toContain('1'));
    expect(screen.getByText('已配置模型路由').parentElement?.textContent).toContain('2');
    expect(screen.getByText('有效密钥').parentElement?.textContent).toContain('1');
    // The request total comes from health, not from the (possibly truncated) list.
    expect(screen.getByText('保留请求记录').parentElement?.textContent).toContain('7');
  });

  it('advances the onboarding steps only as each prerequisite is really met', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    // A demo source is not the operator's own upstream, so it must not tick step 1.
    vi.spyOn(api, 'sources').mockResolvedValue([source({ is_demo: true })]);
    vi.spyOn(api, 'keys').mockResolvedValue([]);
    vi.spyOn(api, 'requests').mockResolvedValue([]);
    mount();
    // The onboarding panel is a plain `section` with no accessible name, so it is
    // addressed by its heading rather than by role.
    const setup = (await screen.findByRole('heading', { name: '快速接入' })).closest('section')!;
    await waitFor(() => expect(within(setup).getByText('0 / 3')).toBeTruthy());
    cleanup();

    // Own source plus an enabled key, but the successful request came from a
    // demo source: step 2 is a real call through the gateway, so it stays open.
    vi.spyOn(api, 'sources').mockResolvedValue([
      source({ id: 'real' }),
      source({ id: 'demo', is_demo: true }),
    ]);
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    vi.spyOn(api, 'requests').mockResolvedValue([record({ id: 'req_demo', source_id: 'demo' })]);
    mount();
    const partial = (await screen.findByRole('heading', { name: '快速接入' })).closest('section')!;
    await waitFor(() => expect(within(partial).getByText('2 / 3')).toBeTruthy());
    // The tick marks are announced, not just drawn, so the state is readable.
    expect(within(partial).getAllByLabelText('已完成')).toHaveLength(2);
  });

  it('shows a failing query instead of pretending the numbers are zero', async () => {
    vi.spyOn(api, 'health').mockResolvedValue(health);
    vi.spyOn(api, 'sources').mockRejectedValue(new Error('boom'));
    vi.spyOn(api, 'keys').mockResolvedValue([]);
    vi.spyOn(api, 'requests').mockResolvedValue([]);
    mount();
    // The failure has to surface: a page that quietly renders 0 for a broken
    // query would look like a working gateway with nothing configured.
    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toBeTruthy();
    // And the affected counter shows an explicit unknown marker, not a zero.
    expect(screen.getByText('已启用上游').parentElement?.textContent).toContain('—');
  });

  it('refreshes every query from the page header', async () => {
    const h = vi.spyOn(api, 'health').mockResolvedValue(health);
    const s = vi.spyOn(api, 'sources').mockResolvedValue([source({})]);
    const k = vi.spyOn(api, 'keys').mockResolvedValue([key]);
    const r = vi.spyOn(api, 'requests').mockResolvedValue([]);
    mount();
    // Wait for the first load to settle: the button is disabled while fetching,
    // and a click on a disabled button would silently do nothing.
    const button = screen.getByRole('button', { name: '刷新' });
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(button);
    // All four sources of truth are re-read; refreshing only one would leave the
    // page showing a mix of old and new data.
    await waitFor(() => {
      expect(h.mock.calls.length).toBeGreaterThan(1);
      expect(s.mock.calls.length).toBeGreaterThan(1);
      expect(k.mock.calls.length).toBeGreaterThan(1);
      expect(r.mock.calls.length).toBeGreaterThan(1);
    });
  });
});
