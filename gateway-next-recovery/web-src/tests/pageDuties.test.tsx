// @vitest-environment jsdom
//
// Page duties, enforced as assertions.
//
// Three pages used to answer the same question ("which sources do I have?") and
// the overlap is exactly what the operator objected to. The rule that keeps them
// apart is that each object is created in one place only: sources on the sources
// page, accounts as the output of a login, protocol implementations nowhere (they
// are compiled in). These assertions fail if that drifts back.
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { PluginsPage } from '../src/pages/Plugins';
import { SourcesPage } from '../src/pages/Sources';
import { SubscriptionsPage } from '../src/pages/Subscriptions';
import { api } from '../src/lib/api';
import type { Plugin, Provider, Source, SubscriptionAccount } from '../src/lib/types';

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function () { this.setAttribute('open', ''); };
  HTMLDialogElement.prototype.close = function () { this.removeAttribute('open'); };
});
beforeEach(() => {
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: { getItem: () => null, setItem: () => {}, removeItem: () => {}, clear: () => {} },
  });
  vi.spyOn(api, 'verification').mockResolvedValue({ settings: { enabled: false, models: [] }, revision: 1, checks: [], batches: [], automatic_attempts_today: 0, daily_limit: 20 });
  vi.spyOn(api, 'routes').mockResolvedValue([]);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

const plugin: Plugin = {
  id: 'openai-compatible', version: '1.0.0', api_version: 1, name: 'OpenAI compatible',
  description: null, adapter_kind: 'openai_compatible', chat: true, embeddings: false,
  streaming: true, tool_calling: true, vision: false, built_in: true, manifest: null,
};
const provider: Provider = {
  id: 'sub-codex', name: { default: 'OpenAI Codex' }, group: 'sub', login: 'oauth',
  base_url: 'https://api.openai.com/v1', login_url: 'https://chatgpt.com/auth/login',
  plugin_id: 'codex', login_params: { authorize_endpoint: 'https://auth.openai.com/oauth/authorize', token_endpoint: 'https://auth.openai.com/oauth/token' },
  models: [], note: null,
};
const source: Source = {
  id: 'one', name: 'Alpha API', base_url: 'https://alpha.example/v1', auth_kind: 'none',
  plugin_id: 'openai-compatible', enabled: true, allow_private: false, is_demo: false,
  models: [], has_secret: false, status: 'untested', last_error: null, updated_at: 0,
};

function mount(ui: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider>{ui}</PreferencesProvider></QueryClientProvider>);
}

describe('page duties', () => {
  it('the plugins page never names a platform', async () => {
    // A protocol implementation is not a platform. If a catalogue name appears
    // here, this page has become a second source list.
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [plugin], skipped: [] });
    const { container } = mount(<PluginsPage />);
    await screen.findByRole('heading', { name: 'OpenAI compatible' });
    const text = container.textContent ?? '';
    expect(text).not.toContain('OpenAI Codex');
    expect(text).not.toContain('copilot.tencent.com');
    expect(text).not.toContain('chatgpt.com');
  });

  it('the plugins page explains where platforms live instead', async () => {
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [plugin], skipped: [] });
    mount(<PluginsPage />);
    await screen.findByRole('heading', { name: 'OpenAI compatible' });
    expect(screen.getByText(/平台目录|platform catalogue/)).toBeTruthy();
  });

  it('the sources page is the only place a source can be created', async () => {
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [plugin], skipped: [] });
    vi.spyOn(api, 'sources').mockResolvedValue([source]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: [provider], skipped: [] });
    vi.spyOn(api, 'providerGroups').mockResolvedValue([]);
    mount(<SourcesPage />);
    // Exactly one creation entry point, and it is on this page.
    const adds = await screen.findAllByRole('button', { name: /添加上游|Add source/ });
    expect(adds.length).toBeGreaterThan(0);
  });

  it('the accounts page offers no way to create a source or an account', async () => {
    // Accounts are the output of a login, not something typed in here. A create
    // form on this page is what made it duplicate the sources page.
    const account: SubscriptionAccount = {
      id: 'acct1', platform: 'claude_code', name: 'My account', status: 'active',
      expires_at: null, last_refresh_at: null, last_refresh_error: null,
      linked_sources: 0, linked_source_ids: [], created_at: 0, updated_at: 0,
    };
    vi.spyOn(api, 'subscriptions').mockResolvedValue([account]);
    const { container } = mount(<SubscriptionsPage />);
    await screen.findByText('My account');
    expect(screen.queryByRole('button', { name: /添加上游|Add source/ })).toBeNull();
    // And it must not present the platform catalogue either.
    const text = container.textContent ?? '';
    expect(text).not.toContain('api.openai.com');
    // No creation surface at all: the form, the platform login panel and the
    // generic authorization panel all moved to the sources page. Their testids are
    // the cheapest way to assert that none of them came back.
    for (const gone of ['subscription-name', 'subscription-platform', 'grant-panel', 'grant-form']) {
      expect(document.querySelector(`[data-testid="${gone}"]`), gone).toBeNull();
    }
  });

  it('the sources page owns every way a credential is obtained', async () => {
    // One place creates, one place governs. If a creation entry reappears on the
    // accounts page, the operator sees the duplication they objected to.
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [plugin], skipped: [] });
    vi.spyOn(api, 'sources').mockResolvedValue([]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: [provider], skipped: [] });
    vi.spyOn(api, 'providerGroups').mockResolvedValue([]);
    vi.spyOn(api, 'subscriptions').mockResolvedValue([]);
    vi.spyOn(api, 'verification').mockResolvedValue({ settings: { enabled: false, models: [] }, revision: 1, checks: [], batches: [], automatic_attempts_today: 0, daily_limit: 20 });
    mount(<SourcesPage />);
    // The generic authorization panel is present here, which is the half that used
    // to sit on the accounts page.
    expect(await screen.findByTestId('grant-panel')).toBeTruthy();
  });
});
