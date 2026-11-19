// @vitest-environment jsdom
//
// The platform catalogue: grouping, fold state, and which button each login kind
// gets. The rule under test is that a platform the gateway cannot log into is
// still listed (with a different action) rather than hidden, and that a
// credential-free lane offers no login button at all — a disabled one reads as
// "something is missing".
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { SourcesPage } from '../src/pages/Sources';
import { api } from '../src/lib/api';
import { GROUP_OPEN_BY_DEFAULT, groupOf, loginIsDriven, providerCounts, providerPreset } from '../src/lib/providers';
import type { Provider, Source } from '../src/lib/types';

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function () { this.setAttribute('open', ''); };
  HTMLDialogElement.prototype.close = function () { this.removeAttribute('open'); };
});
beforeEach(() => {
  const values = new Map<string, string>();
  const storage = {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => { values.set(key, value); },
    removeItem: (key: string) => { values.delete(key); },
    clear: () => values.clear(),
  };
  Object.defineProperty(window, 'localStorage', { configurable: true, value: storage });
  vi.spyOn(window, 'confirm').mockReturnValue(true);
  vi.spyOn(api, 'verification').mockResolvedValue({ settings: { enabled: false, models: [] }, revision: 1, checks: [], batches: [], automatic_attempts_today: 0, daily_limit: 20 });
  vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [], skipped: [] });
  vi.spyOn(api, 'routes').mockResolvedValue([]);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

function provider(overrides: Partial<Provider> = {}): Provider {
  return {
    id: 'api-one', name: { default: 'Platform One' }, group: 'official', login: 'manual',
    base_url: 'https://api.example/v1', login_url: null, plugin_id: 'openai-compatible',
    login_params: null, models: ['m-a', 'm-b'], note: null, ...overrides,
  };
}

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider><SourcesPage /></PreferencesProvider></QueryClientProvider>);
}

const catalogue: Provider[] = [
  provider({ id: 'api-one', name: { default: 'Official One' }, group: 'official', login: 'manual' }),
  provider({ id: 'sub-one', name: { default: 'Sub One' }, group: 'sub', login: 'oauth', login_params: { token_endpoint: 'https://a.example/token' } }),
  provider({ id: 'client-one', name: { default: 'Client One' }, group: 'client', login: 'device', login_params: { token_endpoint: 'https://a.example/token' } }),
  provider({ id: 'qr-one', name: { default: 'Qr One' }, group: 'client', login: 'qr' }),
  provider({ id: 'free-one', name: { default: 'Free One' }, group: 'free', login: 'none' }),
];

describe('platform catalogue', () => {
  it('shows one category at a time, chosen from a category rail', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: catalogue, skipped: [] });
    vi.spyOn(api, 'providerGroups').mockResolvedValue([
      { group: 'official', count: 1 }, { group: 'sub', count: 1 }, { group: 'client', count: 2 },
      { group: 'free', count: 1 }, { group: 'custom', count: 0 },
    ]);
    mount();
    await screen.findByText('平台目录');
    // Every category is listed in the rail, with its count.
    for (const group of ['official', 'sub', 'client', 'free', 'custom'] as const) {
      expect(screen.getByTestId(`catalogue-group-${group}`)).toBeTruthy();
    }
    // Only one category's platforms are rendered. The first non-empty one is
    // selected automatically so a fresh install never lands on an empty pane.
    expect(screen.getByTestId('provider-api-one')).toBeTruthy();
    expect(screen.queryByTestId('provider-client-one')).toBeNull();
    expect(screen.queryByTestId('provider-free-one')).toBeNull();
    // Picking another category replaces the list rather than adding to it.
    fireEvent.click(screen.getByTestId('catalogue-group-client'));
    expect(await screen.findByTestId('provider-client-one')).toBeTruthy();
    expect(screen.queryByTestId('provider-api-one')).toBeNull();
  });

  it('moves the category selection to wherever a search hits', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: catalogue, skipped: [] });
    vi.spyOn(api, 'providerGroups').mockResolvedValue([]);
    mount();
    await screen.findByText('平台目录');
    // `sub-one` is not in the currently shown category. Searching must switch to
    // it rather than reporting "no matches" while it sits one click away.
    fireEvent.change(screen.getByLabelText('搜索名称、地址或模型 ID'), { target: { value: 'Sub One' } });
    expect(await screen.findByTestId('provider-sub-one')).toBeTruthy();
    expect(screen.queryByTestId('provider-api-one')).toBeNull();
  });

  it('offers a login button only for a flow it can drive, and none for a free lane', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: catalogue, skipped: [] });
    vi.spyOn(api, 'providerGroups').mockResolvedValue([]);
    mount();
    await screen.findByText('平台目录');
    // device and qr are driven; each is in the client category.
    fireEvent.click(screen.getByTestId('catalogue-group-client'));
    expect(await screen.findByTestId('provider-login-client-one')).toBeTruthy();
    expect(screen.getByTestId('provider-login-qr-one')).toBeTruthy();
    // A credential-free lane must state it, not show a disabled control.
    fireEvent.click(screen.getByTestId('catalogue-group-free'));
    expect(await screen.findByTestId('provider-nocred-free-one')).toBeTruthy();
    expect(screen.queryByTestId('provider-login-free-one')).toBeNull();
  });

  it('pre-fills the form from the platform the operator picked', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: [provider({ id: 'client-two', name: { default: 'Client Two' }, group: 'client' })], skipped: [] });
    vi.spyOn(api, 'providerGroups').mockResolvedValue([]);
    mount();
    await screen.findByTestId('provider-add-client-two');
    fireEvent.click(screen.getByTestId('provider-add-client-two'));
    await waitFor(() => expect(screen.getByTestId('source-form')).toBeTruthy());
    expect((screen.getByTestId('source-name') as HTMLInputElement).value).toBe('Client Two');
    expect((screen.getByTestId('source-url') as HTMLInputElement).value).toBe('https://api.example/v1');
  });

  it('keeps configured sources above the catalogue', async () => {
    const source: Source = { id: 's1', name: 'Existing', base_url: 'https://a.example/v1', auth_kind: 'none', plugin_id: 'openai-compatible', enabled: true, allow_private: false, is_demo: false, models: [], has_secret: false, status: 'untested', last_error: null, updated_at: 0 };
    vi.spyOn(api, 'sources').mockResolvedValue([source]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: catalogue, skipped: [] });
    vi.spyOn(api, 'providerGroups').mockResolvedValue([]);
    mount();
    // Configured sources come first: an operator who already has sources wants to
    // manage them, not to re-read the catalogue. One source is below the fold
    // threshold, so the block starts expanded.
    expect(await screen.findByTestId('configured-sources')).toBeTruthy();
    // The source's own card, addressed by id: its name also appears elsewhere on
    // the page (route and pool selectors), so matching on text finds several.
    expect(screen.getByTestId('source-s1')).toBeTruthy();
    expect(screen.getByTestId('provider-summary')).toBeTruthy();
    const order = [...document.querySelectorAll('[data-testid="configured-sources"],[data-testid="provider-catalogue"]')]
      .map(node => node.getAttribute('data-testid'));
    expect(order).toEqual(['configured-sources', 'provider-catalogue']);
  });
});

describe('catalogue helpers', () => {
  it('falls back to custom rather than dropping an unknown group', () => {
    const unknown = provider({ group: 'brand-new' as Provider['group'] });
    expect(groupOf(unknown)).toBe('custom');
  });
  it('separates a flow the gateway drives from one it cannot', () => {
    expect(loginIsDriven('device')).toBe(true);
    expect(loginIsDriven('oauth')).toBe(true);
    expect(loginIsDriven('qr')).toBe(true);
    expect(loginIsDriven('one_click')).toBe(true);
    expect(loginIsDriven('manual')).toBe(false);
    expect(loginIsDriven('none')).toBe(false);
  });
  it('resolves the display name in the reader language for a preset', () => {
    const localized = provider({ name: { default: 'English', translations: { 'zh-CN': '中文' } } });
    expect(providerPreset(localized, 'zh').name).toBe('中文');
    expect(providerPreset(localized, 'en').name).toBe('English');
  });
  it('counts totals from the catalogue, not from a constant', () => {
    const counts = providerCounts(catalogue, new Set(['client-one']));
    expect(counts.total).toBe(5);
    expect(counts.linked).toBe(1);
    expect(counts.driven).toBe(3);
  });
  it('has a default fold state for every group', () => {
    expect(Object.keys(GROUP_OPEN_BY_DEFAULT).sort()).toEqual(['client', 'custom', 'free', 'official', 'sub']);
  });
});

describe('configured sources fold', () => {
  const many = (count: number): Source[] => Array.from({ length: count }, (_, index) => ({
    id: `s${index}`, name: `Source ${index}`, base_url: `https://s${index}.example/v1`, auth_kind: 'none',
    plugin_id: 'openai-compatible', enabled: true, allow_private: false, is_demo: false,
    models: ['m'], has_secret: false, status: 'untested', last_error: null, updated_at: 0,
  }));

  it('starts open when there are few sources, so a fresh install is not empty', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue(many(2));
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: [], skipped: [] });
    vi.spyOn(api, 'providerGroups').mockResolvedValue([]);
    mount();
    // Two sources is below the threshold: their cards are visible without a click.
    expect(await screen.findByTestId('source-s0')).toBeTruthy();
    expect(screen.getByTestId(`configured-toggle`).getAttribute('aria-expanded')).toBe('true');
  });

  it('starts folded once the list would dominate the page, and remembers a choice', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue(many(5));
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: [], skipped: [] });
    vi.spyOn(api, 'providerGroups').mockResolvedValue([]);
    mount();
    const toggle = await screen.findByTestId('configured-toggle');
    // Five sources is past the threshold: the summary row is the default, so the
    // page opens on its categories rather than 7000px of cards.
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    expect(screen.queryByTestId('source-s0')).toBeNull();
    // The count is still stated, so folding does not hide that sources exist.
    expect(toggle.textContent).toContain('5');

    fireEvent.click(toggle);
    expect(await screen.findByTestId('source-s0')).toBeTruthy();
    // The choice persists, so the page does not re-fold on every visit.
    expect(window.localStorage.getItem('gateway.configured-sources')).toBe('open');
  });

  it('an explicit open overrides the threshold in the other direction too', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue(many(5));
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: [], skipped: [] });
    vi.spyOn(api, 'providerGroups').mockResolvedValue([]);
    window.localStorage.setItem('gateway.configured-sources', 'open');
    mount();
    expect(await screen.findByTestId('source-s0')).toBeTruthy();
  });
});
