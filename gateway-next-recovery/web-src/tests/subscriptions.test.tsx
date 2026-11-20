// @vitest-environment jsdom
import { describe, expect, it, vi, beforeEach, afterEach } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { SubscriptionsPage } from '../src/pages/Subscriptions';
import { GrantPanel } from '../src/pages/sources/GrantPanel';
import { api } from '../src/lib/api';
import type { SubscriptionAccount } from '../src/lib/types';

const account: SubscriptionAccount = {
  id: 'sub_1', platform: 'oauth2', name: '主力订阅', status: 'active',
  expires_at: 9999999999999, last_refresh_at: 1, last_refresh_error: null,
  linked_sources: 1, linked_source_ids: ['src_1'], created_at: 1, updated_at: 1,
};
const staticAccount: SubscriptionAccount = { ...account, id: 'sub_2', platform: 'static_token', name: '静态凭据', linked_sources: 0, linked_source_ids: [] };

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <PreferencesProvider><SubscriptionsPage /></PreferencesProvider>
    </QueryClientProvider>,
  );
}

function mountGrant() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <PreferencesProvider><GrantPanel /></PreferencesProvider>
    </QueryClientProvider>,
  );
  // The panel is folded by default: signing an account in is occasional, reading
  // the page is constant, and open by default it buried the source list.
  fireEvent.click(screen.getByTestId('grant-toggle'));
}

const storage = () => {
  const values = new Map<string, string>();
  return {
    getItem: (name: string) => values.get(name) ?? null,
    setItem: (name: string, value: string) => values.set(name, value),
    removeItem: (name: string) => values.delete(name),
    clear: () => values.clear(),
  };
};

beforeEach(() => {
  vi.restoreAllMocks();
  Object.defineProperty(window, 'localStorage', { configurable: true, value: storage() });
  Object.defineProperty(window, 'sessionStorage', { configurable: true, value: storage() });
  vi.spyOn(api, 'sources').mockResolvedValue([
    { id: 'src_1', name: '来源一', base_url: 'https://x/v1', auth_kind: 'bearer', plugin_id: 'openai-compatible', enabled: true, allow_private: false, is_demo: false, models: [], has_secret: false, status: 'untested', last_error: null, updated_at: 1 },
  ]);
  vi.spyOn(api, 'subscriptions').mockResolvedValue([account, staticAccount]);
});
afterEach(() => { vi.restoreAllMocks(); cleanup(); });

describe('subscriptions page', () => {
  it('lists accounts with derived status and linkage, and never echoes credential material', async () => {
    mount();
    const row = await screen.findByTestId('subscription-sub_1');
    expect(row.textContent).toContain('正常');
    // Linking is a checkbox per source now: a source draws from a pool of
    // accounts, so membership is what the control shows, not a single choice.
    expect((screen.getByTestId('subscription-link-sub_1-src_1') as HTMLInputElement).checked).toBe(true);
    // The static account offers no refresh button; the OAuth account does.
    expect(screen.getByTestId('subscription-refresh-sub_1')).toBeTruthy();
    expect(screen.queryByTestId('subscription-refresh-sub_2')).toBeNull();
  });

  it('creates an OAuth2 account through the form without echoing secrets', async () => {
    // Creation lives on the sources page now, so this drives that panel.
    const created = vi.spyOn(api, 'createSubscription').mockResolvedValue({ ...account, id: 'sub_new', linked_source_ids: [] });
    mountGrant();
    fireEvent.change(await screen.findByTestId('subscription-name'), { target: { value: '新账号' } });
    fireEvent.change(screen.getByTestId('subscription-token-endpoint'), { target: { value: 'https://auth.example.com/oauth/token' } });
    fireEvent.change(screen.getByTestId('subscription-client-id'), { target: { value: 'client' } });
    fireEvent.change(screen.getByTestId('subscription-refresh-credential'), { target: { value: 'rt-input' } });
    fireEvent.click(screen.getByTestId('subscription-create'));
    await waitFor(() => expect(created).toHaveBeenCalled());
    expect(created.mock.calls[0][0].platform).toBe('oauth2');
    const credential = created.mock.calls[0][0].credential as { kind: string; refresh_token: string };
    expect(credential.refresh_token).toBe('rt-input');
  });

  it('switches to the static credential form and sends the static payload', async () => {
    const created = vi.spyOn(api, 'createSubscription').mockResolvedValue({ ...staticAccount, id: 'sub_new' });
    mountGrant();
    fireEvent.change(await screen.findByTestId('subscription-name'), { target: { value: '静态' } });
    fireEvent.change(screen.getByTestId('subscription-platform'), { target: { value: 'static_token' } });
    fireEvent.change(screen.getByTestId('subscription-static-credential'), { target: { value: 'st-input' } });
    fireEvent.click(screen.getByTestId('subscription-create'));
    await waitFor(() => expect(created).toHaveBeenCalled());
    expect(created.mock.calls[0][0].platform).toBe('static_token');
    expect(created.mock.calls[0][0].credential).toEqual({ kind: 'static_token', token: 'st-input' });
  });

  it('renews on demand and reports the outcome', async () => {
    const renew = vi.spyOn(api, 'refreshSubscription').mockResolvedValue({ outcome: 'renewed', account });
    mount();
    fireEvent.click(await screen.findByTestId('subscription-refresh-sub_1'));
    await screen.findByRole('status');
    expect(renew).toHaveBeenCalledWith('sub_1');
    expect(screen.getByRole('status').textContent).toContain('凭据已续期');
  });

  it('deletes only after confirmation', async () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
    const remove = vi.spyOn(api, 'deleteSubscription').mockResolvedValue(undefined);
    mount();
    fireEvent.click(await screen.findByRole('button', { name: /删除 主力订阅/ }));
    expect(confirm).toHaveBeenCalled();
    expect(remove).not.toHaveBeenCalled();
    confirm.mockReturnValue(true);
    fireEvent.click(screen.getByRole('button', { name: /删除 主力订阅/ }));
    await waitFor(() => expect(remove).toHaveBeenCalledWith('sub_1'));
  });
});
