// @vitest-environment jsdom
import { StrictMode } from 'react';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { App } from '../src/App';
import { AuthProvider } from '../src/components/Auth';
import { PreferencesProvider } from '../src/components/Preferences';
import { adminToken, setAdminToken } from '../src/lib/auth';
import { queryClient } from '../src/lib/queries';
import type { Health } from '../src/lib/types';

const health: Health = { version: 'test', mode: 'local', database: 'sqlite_wal', encryption: 'windows_dpapi', sources: 0, enabled_sources: 0, requests: 0, plugins: 1, skipped_plugins: 0, admin_auth_required: true, data_auth_required: true, limitations: [] };
const key = { id: 'key-one', label: 'Client', prefix: 'gw_test', enabled: true, created_at: 0 };
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });
const unauthorized = () => json({ error: { code: 'ADMIN_AUTH_REQUIRED' } }, 401);
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>(done => { resolve = done; });
  return { promise, resolve };
}
function storage() {
  const values = new Map<string, string>();
  return { getItem: (name: string) => values.get(name) ?? null, setItem: vi.fn((name: string, value: string) => { values.set(name, value); }), removeItem: (name: string) => { values.delete(name); } };
}
let fetchMock: ReturnType<typeof vi.fn<typeof fetch>>;
function mount() {
  return render(<StrictMode><PreferencesProvider><QueryClientProvider client={queryClient}><AuthProvider><App /></AuthProvider></QueryClientProvider></PreferencesProvider></StrictMode>);
}
function login(value = 'valid-admin') {
  fireEvent.change(screen.getByLabelText(/管理员令牌|Admin token/), { target: { value } });
  fireEvent.click(screen.getByRole('button', { name: /^(连接|Connect)$/ }));
}
function navigate(page: string) {
  act(() => { window.history.replaceState(null, '', `#${page}`); window.dispatchEvent(new Event('hashchange')); });
}
function expectLocked() {
  expect(screen.getByRole('heading', { name: /连接到网关|Connect to your gateway/ })).toBeTruthy();
  expect(screen.queryByRole('navigation')).toBeNull();
  expect(document.querySelector('.app-shell')).toBeNull();
  expect(document.querySelector('#main-content')).toBeNull();
}
beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function () { this.setAttribute('open', ''); };
  HTMLDialogElement.prototype.close = function () { this.removeAttribute('open'); };
});
beforeEach(() => {
  Object.defineProperty(window, 'localStorage', { configurable: true, value: storage() });
  Object.defineProperty(window, 'sessionStorage', { configurable: true, value: storage() });
  setAdminToken(''); queryClient.clear();
  window.history.replaceState(null, '', '#overview');
  vi.spyOn(window, 'scrollTo').mockImplementation(() => undefined);
  // Source actions confirm before running; jsdom does not implement confirm().
  vi.spyOn(window, 'confirm').mockReturnValue(true);
  fetchMock = vi.fn<typeof fetch>().mockImplementation(async path => json(String(path).endsWith('/health') ? health : []));
  vi.stubGlobal('fetch', fetchMock);
});
afterEach(() => { cleanup(); queryClient.clear(); setAdminToken(''); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

describe('public auth gate', () => {
  it('mounts only the public themed login with no protected queries and keeps preference controls usable', () => {
    mount(); expectLocked();
    expect(fetchMock).not.toHaveBeenCalled();
    expect(queryClient.getQueryCache().getAll()).toHaveLength(0);
    fireEvent.change(screen.getByTestId('language-select'), { target: { value: 'en' } });
    fireEvent.click(screen.getByTestId('theme-toggle'));
    expect(screen.getByRole('heading', { name: 'Connect to your gateway' })).toBeTruthy();
    expect(document.documentElement.dataset.theme).toBe('light');
    expect(document.documentElement.lang).toBe('en');
    expect(fetchMock).not.toHaveBeenCalled();
  });
  it.each(['invalid', 'network'] as const)('clears a %s login token and displays a localized error without mounting protected content', async failure => {
    fetchMock.mockImplementation(async () => { if (failure === 'network') throw new TypeError('offline'); return unauthorized(); });
    mount(); login('bad-token');
    const error = await screen.findByRole('alert');
    expect(error.textContent).toContain(failure === 'invalid' ? '请输入有效的管理员令牌' : '网络不可用');
    expectLocked();
    expect(adminToken()).toBe('');
    expect(window.sessionStorage.getItem('gateway.console.admin')).toBeNull();
    expect((screen.getByLabelText(/^管理员令牌/) as HTMLInputElement).value).toBe('');
    fireEvent.change(screen.getByTestId('language-select'), { target: { value: 'en' } });
    expect(screen.getByRole('alert').textContent).toContain(failure === 'invalid' ? 'Enter a valid admin token.' : 'Network unavailable.');
    expect(fetchMock).toHaveBeenCalledTimes(1); // No retries or mutation replay.
    expect(fetchMock.mock.calls[0][0]).toBe('/api/v1/health');
    expect(queryClient.getQueryCache().getAll()).toHaveLength(0);
    expect(queryClient.getMutationCache().getAll()).toHaveLength(0);
  });
  it('validates health with the admin header before restoring the deep link and mounting pages', async () => {
    window.history.replaceState(null, '', '#keys');
    const validation = deferred<Response>();
    fetchMock.mockImplementation(async (path, init) => {
      if (String(path).endsWith('/health')) return validation.promise;
      expect(init?.headers && new Headers(init.headers).get('X-Gateway-Admin')).toBe('valid-admin');
      return json([]);
    });
    mount(); login('  valid-admin  '); expectLocked();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(screen.getByRole('status').textContent).toContain('正在验证管理员令牌');
    const [path, init] = fetchMock.mock.calls[0];
    expect(path).toBe('/api/v1/health');
    expect(new Headers(init?.headers).get('X-Gateway-Admin')).toBe('valid-admin');
    expect(init).toMatchObject({ credentials: 'same-origin', cache: 'no-store', redirect: 'error' });
    await act(async () => { validation.resolve(json(health)); });
    await screen.findByTestId('key-label');
    expect(screen.getByTestId('nav-keys').getAttribute('aria-current')).toBe('page');
    expect(window.location.hash).toBe('#keys');
    expect(window.sessionStorage.getItem('gateway.console.admin')).toBe('valid-admin');
    expect(window.localStorage.getItem('gateway.console.admin')).toBeNull();
    expect(window.localStorage.setItem).not.toHaveBeenCalled();
  });
  it('revalidates a restored token before mounting even when cached data already exists', async () => {
    setAdminToken('saved-admin');
    queryClient.setQueryData(['health'], health);
    const validation = deferred<Response>();
    fetchMock.mockImplementation(async path => String(path).endsWith('/health') ? validation.promise : json([]));
    mount(); expectLocked();
    expect(fetchMock.mock.calls.every(([path]) => path === '/api/v1/health')).toBe(true);
    expect(queryClient.getQueryCache().getAll()).toHaveLength(0);
    await act(async () => { validation.resolve(json(health)); });
    await screen.findByRole('navigation');
    expect(new Headers(fetchMock.mock.calls.at(-1)?.[1]?.headers).get('X-Gateway-Admin')).toBe('saved-admin');
  });
  it.each(['invalid', 'network'] as const)('rejects a %s restored session without showing protected pages', async failure => {
    setAdminToken('saved-admin');
    fetchMock.mockImplementation(async () => { if (failure === 'network') throw new TypeError('offline'); return unauthorized(); });
    mount();
    await screen.findByRole('alert'); expectLocked();
    expect(adminToken()).toBe('');
    expect(window.sessionStorage.getItem('gateway.console.admin')).toBeNull();
    expect(fetchMock.mock.calls.every(([path]) => path === '/api/v1/health')).toBe(true);
  });
  it('keeps the requested route through a failed login and a subsequent successful login', async () => {
    window.history.replaceState(null, '', '#sources');
    fetchMock.mockResolvedValueOnce(unauthorized());
    mount(); login('wrong'); await screen.findByRole('alert');
    expect(window.location.hash).toBe('#sources');
    login(); await screen.findByTestId('source-add');
    expect(screen.getByTestId('nav-sources').getAttribute('aria-current')).toBe('page');
    expect(screen.queryByRole('alert')).toBeNull();
  });
});

describe('protected session teardown', () => {
  it('unmounts visited forms and one-time secrets, cancels queries and clears both caches on logout', async () => {
    window.history.replaceState(null, '', '#sources');
    mount(); login();
    fireEvent.click(await screen.findByTestId('source-add'));
    // The add button opens the picker, not a form: the form's shape depends on
    // the platform, so there is nothing to fill until one is chosen.
    fireEvent.click(await screen.findByTestId('drawer-custom'));
    // The custom endpoint's own drawer: protocol, address, key. A typed address is
    // the draft this test checks is destroyed by logging out.
    fireEvent.change(await screen.findByTestId('custom-endpoint-url'), { target: { value: 'https://draft.example/v1' } });
    navigate('keys');
    await screen.findByTestId('key-label');
    fetchMock.mockImplementation(async (path, init) => {
      if (String(path).endsWith('/keys') && init?.method === 'POST') return json({ key, token: 'one-time-secret' });
      return json(String(path).endsWith('/health') ? health : []);
    });
    fireEvent.change(screen.getByTestId('key-label'), { target: { value: 'Client' } });
    fireEvent.click(screen.getByTestId('key-create'));
    await screen.findByRole('dialog', { name: '新访问密钥' });
    expect((screen.getByRole('textbox', { name: /仅展示一次/ }) as HTMLTextAreaElement).value).toBe('one-time-secret');
    queryClient.getMutationCache().build(queryClient, { mutationFn: async () => undefined });
    const pending = deferred<string>(); let signal: AbortSignal | undefined;
    void queryClient.fetchQuery({ queryKey: ['pending-session'], queryFn: context => { signal = context.signal; return pending.promise; } }).catch(() => undefined);
    fireEvent.click(screen.getByRole('button', { name: '退出登录' }));
    expectLocked(); expect(signal?.aborted).toBe(true);
    expect(adminToken()).toBe(''); expect(window.sessionStorage.getItem('gateway.console.admin')).toBeNull();
    expect(screen.queryByRole('dialog', { hidden: true })).toBeNull();
    // The draft's address, protocol and key must all be gone with the component.
    expect(document.querySelector('[data-testid="custom-endpoint-url"]')).toBeNull();
    expect(document.querySelector('[data-testid="custom-endpoint-key"]')).toBeNull();
    expect(document.querySelector('[data-testid="custom-endpoint-drawer"]')).toBeNull();
    expect(queryClient.getQueryCache().getAll()).toHaveLength(0);
    expect(queryClient.getMutationCache().getAll()).toHaveLength(0);
    await act(async () => { pending.resolve('old private data'); });
    expect(queryClient.getQueryCache().getAll()).toHaveLength(0);
    login('another-admin'); await screen.findByTestId('key-label');
    expect(screen.queryByRole('dialog')).toBeNull();
    expect((screen.getByTestId('key-label') as HTMLInputElement).value).toBe('');
    // Same path as the first draft: the add button opens the picker, and a custom
    // endpoint is what it was. The assertion is that the *draft is gone*, which is
    // what this test is about — not how the form is reached.
    // Generous timeouts, because this assertion is about the draft being gone and
    // not about how fast a drawer opens. With the default 1s polling window this
    // step failed once while the full suite ran alongside a compile and passed on
    // every other run: the machine's load decided the result, not the behaviour.
    navigate('sources');
    fireEvent.click(await screen.findByTestId('source-add', {}, { timeout: 5000 }));
    fireEvent.click(await screen.findByTestId('drawer-custom', {}, { timeout: 5000 }));
    // The custom endpoint has its own three-field drawer, so "the draft is gone"
    // is asserted on the fields that drawer actually has. Asserting on
    // `source-name` here would test the old shared form and pass for the wrong
    // reason once that form stopped being what this entry point opens.
    expect((await screen.findByTestId('custom-endpoint-url', {}, { timeout: 5000 }) as HTMLInputElement).value).toBe('');
    expect((await screen.findByTestId('custom-endpoint-key', {}, { timeout: 5000 }) as HTMLInputElement).value).toBe('');
    expect(fetchMock.mock.calls.filter(([, init]) => init?.method === 'POST')).toHaveLength(1);
  });
  it('fails closed on a protected mutation 401 and never replays it after reauthentication', async () => {
    window.history.replaceState(null, '', '#keys');
    mount(); login(); await screen.findByTestId('key-label');
    fetchMock.mockImplementation(async (path, init) => init?.method === 'POST' ? unauthorized() : json(String(path).endsWith('/health') ? health : []));
    fireEvent.change(screen.getByTestId('key-label'), { target: { value: 'Do not replay' } });
    fireEvent.click(screen.getByTestId('key-create'));
    await screen.findByRole('alert'); expectLocked(); expect(adminToken()).toBe('');
    expect(queryClient.getMutationCache().getAll()).toHaveLength(0);
    login(); await screen.findByTestId('key-label');
    expect((screen.getByTestId('key-label') as HTMLInputElement).value).toBe('');
    expect(fetchMock.mock.calls.filter(([, init]) => init?.method === 'POST')).toHaveLength(1);
  });
  it('does not restart verification queries when a source mutation finishes after logout', async () => {
    window.history.replaceState(null, '', '#sources');
    const source = { id: 'one', name: 'Test', base_url: 'https://example.com/v1', auth_kind: 'none', plugin_id: 'openai-compatible', enabled: true, allow_private: false, is_demo: false, models: ['model'], has_secret: false, status: 'untested', last_error: null, updated_at: 0 };
    const completion = deferred<Response>();
    fetchMock.mockImplementation(async (path, init) => {
      if (init?.method === 'POST') return completion.promise;
      if (String(path).endsWith('/verification')) return json({ settings: { enabled: false, models: [] }, revision: 1, checks: [], batches: [], automatic_attempts_today: 0, daily_limit: 20 });
      return json(String(path).endsWith('/health') ? health : [source]);
    });
    vi.spyOn(window, 'confirm').mockReturnValue(true);
    mount(); login();
    fireEvent.click(await screen.findByRole('button', { name: '同步模型' }));
    await waitFor(() => expect(fetchMock.mock.calls.some(([, init]) => init?.method === 'POST')).toBe(true));
    fireEvent.click(screen.getByRole('button', { name: '退出登录' }));
    const count = fetchMock.mock.calls.length;
    await act(async () => { completion.resolve(json(source)); });
    expectLocked(); expect(fetchMock).toHaveBeenCalledTimes(count);
    expect(queryClient.getQueryCache().getAll()).toHaveLength(0);
    expect(queryClient.getMutationCache().getAll()).toHaveLength(0);
  });
});
