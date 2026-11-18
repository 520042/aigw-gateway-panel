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
  it('groups platforms by where the credential comes from', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: catalogue, skipped: [] });
    vi.spyOn(api, 'providerGroups').mockResolvedValue([
      { group: 'official', count: 1 }, { group: 'sub', count: 1 }, { group: 'client', count: 2 },
      { group: 'free', count: 1 }, { group: 'custom', count: 0 },
    ]);
    mount();
    await screen.findByText('平台目录');
    // Client and free lanes are open by default; official and sub are folded, so
    // their cards are absent until the operator opens them.
    expect(screen.getByTestId('provider-client-one')).toBeTruthy();
    expect(screen.getByTestId('provider-free-one')).toBeTruthy();
    expect(screen.queryByTestId('provider-api-one')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: /官方 Key/ }));
    expect(await screen.findByTestId('provider-api-one')).toBeTruthy();
  });

  it('opens a folded group when a search matches inside it', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: catalogue, skipped: [] });
    vi.spyOn(api, 'providerGroups').mockResolvedValue([]);
    mount();
    await screen.findByText('平台目录');
    // `sub-one` lives in a folded group; searching for it must reveal it rather
    // than reporting no match.
    fireEvent.change(screen.getByLabelText('搜索名称、地址或模型 ID'), { target: { value: 'Sub One' } });
    expect(await screen.findByTestId('provider-sub-one')).toBeTruthy();
    expect(screen.queryByTestId('provider-client-one')).toBeNull();
  });

  it('offers a login button only for a flow it can drive, and none for a free lane', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: catalogue, skipped: [] });
    vi.spyOn(api, 'providerGroups').mockResolvedValue([]);
    mount();
    await screen.findByText('平台目录');
    // device and qr are driven; manual is not.
    expect(screen.getByTestId('provider-login-client-one')).toBeTruthy();
    expect(screen.getByTestId('provider-login-qr-one')).toBeTruthy();
    // A credential-free lane must state it, not show a disabled control.
    expect(screen.getByTestId('provider-nocred-free-one')).toBeTruthy();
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
    // manage them, not to re-read the catalogue.
    expect(await screen.findByTestId('configured-sources')).toBeTruthy();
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
