import { describe, expect, it } from 'vitest';
import { runInNewContext } from 'node:vm';
import { clientExamples, clientRoutes, selectedClientRoute, shellQuote } from '../src/lib/clientExamples';

const connection = { id: 'pc-source-1', name: 'Example', enabled: true, models: ['model-a'] };

// Decode only the single-quote representation emitted by shellQuote; never run a shell.
function unquote(value: string): string {
  expect(value.startsWith("'") && value.endsWith("'")).toBe(true);
  const segments = value.slice(1, -1).split(`'"'"'`);
  for (const segment of segments) expect(segment).not.toContain("'");
  return segments.join("'");
}

describe('client routes', () => {
  it('uses only enabled connections with nonblank models and explicit connection ids', () => {
    const routes = clientRoutes([
      { ...connection, models: ['model-a', 'model-a', '', '  '] },
      { ...connection, id: 'off', enabled: false },
      { ...connection, id: 'pc-source-2', name: 'Second' },
    ]);
    expect(routes.map(route => route.model)).toEqual(['model-a@pc-source-1', 'model-a@pc-source-2']);
    expect(new Set(routes.map(route => route.id)).size).toBe(2);
  });

  it('requires explicit selection and never substitutes a stale route', () => {
    const routes = clientRoutes([connection]);
    expect(selectedClientRoute(routes, '')).toBeUndefined();
    expect(selectedClientRoute(routes, routes[0].id)).toEqual(routes[0]);
    const replacement = clientRoutes([{ ...connection, id: 'replacement' }]);
    expect(selectedClientRoute(replacement, routes[0].id)).toBeUndefined();
    expect(selectedClientRoute(clientRoutes([{ ...connection, enabled: false }]), routes[0].id)).toBeUndefined();
    expect(selectedClientRoute(clientRoutes([{ ...connection, models: ['other'] }]), routes[0].id)).toBeUndefined();
  });
});

describe('client examples', () => {
  it('derives the gateway endpoint from the page origin and uses only environment credentials', () => {
    const result = clientExamples('https://gateway.example:8443/console/keys', 'model-a@source-1');
    expect(result.baseUrl).toBe('https://gateway.example:8443/v1');
    expect(result.curl).toContain("'https://gateway.example:8443/v1/chat/completions'");
    expect(result.curl).toContain('${GATEWAY_API_KEY:?');
    expect(result.curl).toContain('Authorization: Bearer ${GATEWAY_API_KEY}');
    expect(result.fetch).toContain('process.env.GATEWAY_API_KEY');
    expect(result.fetch).not.toContain('localStorage');
  });

  it.each(["a'b", '$(touch injected); `id` & $HOME', 'a"\\b\r\nnext', '</script>\u2028\u2029', '你好'])('quotes shell data literally: %s', value => {
    expect(unquote(shellQuote(value))).toBe(value);
    const model = `${value}@source'";$()`;
    const { curl } = clientExamples('http://localhost:8080', model);
    const encodedBody = curl.slice(curl.indexOf('  --data-raw ') + '  --data-raw '.length);
    expect(JSON.parse(unquote(encodedBody))).toEqual({
      model, messages: [{ role: 'user', content: 'Hello' }], stream: false,
    });
  });

  it('keeps injection characters as JavaScript data without sending a real request', async () => {
    const model = 'x"}); globalThis.injected = true; //\n\'` ${process.env.SECRET} \\ \u2028\u2029@src';
    const { fetch: snippet } = clientExamples('https://gateway.example', model);
    const calls: { url: string; init: { headers: Record<string, string>; body: string } }[] = [];
    // Runtime-generated placeholder: no credential-looking literal in test source.
    const placeholder = ['unit', 'test', Date.now().toString(36)].join('-');
    const context = {
      process: { env: { GATEWAY_API_KEY: placeholder } },
      fetch: async (url: string, init: { headers: Record<string, string>; body: string }) => {
        calls.push({ url, init });
        return { ok: true, json: async () => ({}) };
      },
      console: { log: () => undefined },
      injected: false,
    };
    await runInNewContext(`(async () => {\n${snippet}\n})()`, context);
    expect(context.injected).toBe(false);
    expect(calls).toHaveLength(1);
    expect(calls[0].url).toBe('https://gateway.example/v1/chat/completions');
    expect(JSON.parse(calls[0].init.body).model).toBe(model);
    expect(calls[0].init.headers.Authorization).toBe(`Bearer ${placeholder}`);
    expect(snippet).not.toContain(placeholder);
  });

  it('fails before fetch if the environment key is missing', async () => {
    const { fetch: snippet } = clientExamples('https://gateway.example', 'model@source');
    let called = false;
    await expect(runInNewContext(`(async () => {\n${snippet}\n})()`, {
      process: { env: {} }, fetch: () => { called = true; },
    })).rejects.toThrow('Set GATEWAY_API_KEY');
    expect(called).toBe(false);
  });
});
