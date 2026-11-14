// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { AuthorizationPanel } from '../src/pages/subscriptions/AuthorizationPanel';
import { api } from '../src/lib/api';

const storage = () => {
  const values = new Map<string, string>();
  return {
    getItem: (name: string) => values.get(name) ?? null,
    setItem: (name: string, value: string) => values.set(name, value),
    removeItem: (name: string) => values.delete(name),
    clear: () => values.clear(),
  };
};

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <PreferencesProvider><AuthorizationPanel /></PreferencesProvider>
    </QueryClientProvider>,
  );
}

function fillCommon() {
  fireEvent.change(screen.getByTestId('authorization-name'), { target: { value: 'auth-acct' } });
  fireEvent.change(screen.getByTestId('authorization-client-id'), { target: { value: 'cid' } });
  fireEvent.change(screen.getByTestId('authorization-token-endpoint'), { target: { value: 'https://p.example/token' } });
}

beforeEach(() => {
  vi.restoreAllMocks();
  Object.defineProperty(window, 'localStorage', { configurable: true, value: storage() });
  Object.defineProperty(window, 'sessionStorage', { configurable: true, value: storage() });
});
afterEach(() => { vi.restoreAllMocks(); cleanup(); vi.useRealTimers(); });

describe('authorization panel', () => {
  it('starts a PKCE flow and shows the URL plus the callback it must use', async () => {
    const start = vi.spyOn(api, 'startPkceAuthorization').mockResolvedValue({
      authorization_id: 'oauth_1',
      authorization_url: 'https://p.example/authorize?state=oauth_1',
      expires_in: 600,
    });
    mount();
    fillCommon();
    fireEvent.change(screen.getByTestId('authorization-endpoint'), { target: { value: 'https://p.example/authorize' } });
    fireEvent.click(screen.getByTestId('authorization-start'));
    await screen.findByTestId('pkce-instructions');
    const input = start.mock.calls[0][0];
    expect(input.redirect_uri).toBe('http://localhost:3000/api/v1/subscriptions/oauth/callback');
    expect(screen.getByTestId('pkce-instructions').textContent).toContain('state=oauth_1');
  });

  it('refuses to start without the flow-specific endpoint', () => {
    mount();
    fillCommon();
    // PKCE selected but no authorize endpoint yet.
    expect((screen.getByTestId('authorization-start') as HTMLButtonElement).disabled).toBe(true);
  });

  it('starts a device flow, shows the user code, and polls until authorized', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const start = vi.spyOn(api, 'startDeviceAuthorization').mockResolvedValue({
      authorization_id: 'oauth_dev', user_code: 'ABCD-1234',
      verification_uri: 'https://p.example/activate', interval_seconds: 1, expires_in: 600,
    });
    const poll = vi.spyOn(api, 'pollDeviceAuthorization')
      .mockResolvedValueOnce({ status: 'pending' })
      .mockResolvedValueOnce({ status: 'authorized' });
    mount();
    fireEvent.change(screen.getByTestId('authorization-flow'), { target: { value: 'device' } });
    fillCommon();
    fireEvent.change(screen.getByTestId('device-endpoint'), { target: { value: 'https://p.example/device/authorize' } });
    fireEvent.click(screen.getByTestId('authorization-start'));
    const instructions = await screen.findByTestId('device-instructions');
    expect(instructions.textContent).toContain('ABCD-1234');
    expect(start).toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1200);
    await vi.advanceTimersByTimeAsync(1200);
    await waitFor(() => expect(poll).toHaveBeenCalled());
    // Once authorized, the pending block disappears.
    await waitFor(() => expect(screen.queryByTestId('device-instructions')).toBeNull());
  });

  it('stops polling when the provider refuses, without leaving a stuck pending block', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.spyOn(api, 'startDeviceAuthorization').mockResolvedValue({
      authorization_id: 'oauth_bad', user_code: 'ZZZZ-9999',
      verification_uri: 'https://p.example/activate', interval_seconds: 1, expires_in: 600,
    });
    vi.spyOn(api, 'pollDeviceAuthorization').mockRejectedValue(new Error('denied'));
    mount();
    fireEvent.change(screen.getByTestId('authorization-flow'), { target: { value: 'device' } });
    fillCommon();
    fireEvent.change(screen.getByTestId('device-endpoint'), { target: { value: 'https://p.example/device/authorize' } });
    fireEvent.click(screen.getByTestId('authorization-start'));
    await screen.findByTestId('device-instructions');
    await vi.advanceTimersByTimeAsync(1500);
    await waitFor(() => expect(screen.queryByTestId('device-instructions')).toBeNull());
  });
});
