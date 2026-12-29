import { afterEach, describe, expect, it, vi } from 'vitest';
import { api, apiRequest } from '../src/lib/api';
import { adminToken, onAuthRequired, setAdminToken } from '../src/lib/auth';
import { sanitize } from '../src/lib/format';
afterEach(() => { setAdminToken(''); vi.unstubAllGlobals(); });
describe('admin API boundary', () => {
  it('uses same-origin admin endpoint, session-only token and JSON for bodyless POST', async () => {
    const memory = new Map<string, string>();
    const sessionStorage = { getItem: (key: string) => memory.get(key) ?? null, setItem: (key: string, value: string) => memory.set(key, value), removeItem: (key: string) => memory.delete(key) };
    const localStorage = { setItem: vi.fn() };
    vi.stubGlobal('window', { sessionStorage, localStorage });
    const fetch = vi.fn().mockImplementation(() => Promise.resolve(new Response('{}', { headers: { 'Content-Type': 'application/json' } })));
    vi.stubGlobal('fetch', fetch); setAdminToken('test-admin');
    await api.syncProviderConnection('pc/a'); await api.rotateKey('key/2');
    expect(fetch.mock.calls[0][0]).toBe('/api/v1/provider-connections/pc%2Fa/sync');
    expect(fetch.mock.calls[1][0]).toBe('/api/v1/keys/key%2F2/rotate');
    for (const [, init] of fetch.mock.calls) {
      expect(init.headers.get('X-Gateway-Admin')).toBe('test-admin');
      expect(init.headers.get('Content-Type')).toBe('application/json');
      expect(init.credentials).toBe('same-origin'); expect(init.redirect).toBe('error');
    }
    expect(localStorage.setItem).not.toHaveBeenCalled(); expect([...memory.values()]).toEqual(['test-admin']);
    setAdminToken(''); expect(memory.size).toBe(0); expect(adminToken()).toBe('');
  });
  it.each([undefined, 'pc_selected'])('serializes the explicit login target only when supplied (%s)', async connectionId => {
    const fetch = vi.fn().mockImplementation(() => Promise.resolve(Response.json({})));
    vi.stubGlobal('fetch', fetch);
    const target = connectionId ? { connection_id: connectionId } : {};
    const fixtureKey = `fixture-${crypto.randomUUID()}`;
    await api.startPlatformLogin({ platform: 'fixture', name: 'Fixture', ...target });
    await api.startPackageLogin('pkg/one', { provider_id: 'fixture', method_index: 0, ...target });
    await api.savePackageAccount('pkg/one', { provider_id: 'fixture', method_index: 0, key: fixtureKey, ...target });
    expect(fetch.mock.calls.map(([path, init]) => [path, JSON.parse(init.body)])).toEqual([
      ['/api/v1/subscriptions/login', { platform: 'fixture', name: 'Fixture', ...target }],
      ['/api/v1/market/packages/pkg%2Fone/login', { provider_id: 'fixture', method_index: 0, ...target }],
      ['/api/v1/market/packages/pkg%2Fone/account', { provider_id: 'fixture', method_index: 0, key: fixtureKey, ...target }],
    ]);
  });
  it('survives blocked session storage without falling back to local storage', () => {
    const window = Object.defineProperty({}, 'sessionStorage', { get() { throw new Error('blocked'); } });
    vi.stubGlobal('window', window); expect(() => setAdminToken('temporary')).not.toThrow(); expect(adminToken()).toBe('temporary');
  });
  it('signals 401 authentication and keeps request id but not raw server error text', async () => {
    const listener = vi.fn(); const unsubscribe = onAuthRequired(listener);
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response(JSON.stringify({ error: { code: 'ADMIN_AUTH_REQUIRED', message: 'secret internal details', request_id: 'req_auth' } }), { status: 401 })));
    await expect(apiRequest('/health')).rejects.toMatchObject({ status: 401, code: 'ADMIN_AUTH_REQUIRED', requestId: 'req_auth', kind: 'authError' });
    expect(listener).toHaveBeenCalledOnce(); unsubscribe();
  });
  it('ignores a late 401 from an old token instead of invalidating the new session', async () => {
    const listener = vi.fn(); const unsubscribe = onAuthRequired(listener);
    let respond!: (response: Response) => void;
    vi.stubGlobal('fetch', vi.fn().mockImplementation(() => new Promise<Response>(resolve => { respond = resolve; })));
    try {
      setAdminToken('old-admin');
      const request = apiRequest('/keys');
      setAdminToken('new-admin');
      respond(new Response('{}', { status: 401 }));
      await expect(request).rejects.toMatchObject({ status: 401 });
      expect(listener).not.toHaveBeenCalled(); expect(adminToken()).toBe('new-admin');
    } finally { unsubscribe(); }
  });
  it('does not process a response or signal auth after its request was cancelled', async () => {
    const listener = vi.fn(); const unsubscribe = onAuthRequired(listener);
    const controller = new AbortController();
    let respond!: (response: Response) => void;
    vi.stubGlobal('fetch', vi.fn().mockImplementation(() => new Promise<Response>(resolve => { respond = resolve; })));
    try {
      const request = api.health(controller.signal);
      controller.abort(); respond(new Response('{}', { status: 401 }));
      await expect(request).rejects.toMatchObject({ name: 'AbortError' });
      expect(listener).not.toHaveBeenCalled();
    } finally { unsubscribe(); }
  });
  it('maps a forbidden response to an actionable permission error', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response(JSON.stringify({ error: { code: 'FORBIDDEN' } }), { status: 403 })));
    await expect(apiRequest('/groups')).rejects.toMatchObject({ status: 403, code: 'FORBIDDEN', kind: 'forbidden' });
  });

  it('handles 204 without JSON', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response(null, { status: 204 })));
    await expect(api.deleteKey('key/one')).resolves.toBeUndefined();
  });

  it('redacts common secret forms, URL credentials and bidi controls from metadata', () => {
    const clean = sanitize('Bearer abc123 api_key=secret123 https://user:pass@host/path?token=sensitive sk-1234567890 \u202e');
    expect(clean).not.toContain('abc123'); expect(clean).not.toContain('secret123'); expect(clean).not.toContain('sensitive'); expect(clean).not.toContain('user:pass'); expect(clean).not.toContain('\u202e');
  });
});
