// Raccoon and Lobster: OpenAI-compatible manifests with distinct wire details.
// Raccoon needs two client headers or the upstream treats the call as
// unauthenticated; Lobster is plain Bearer with exact lowercase model names.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-raccoon-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const RACCOON_TOKEN = 'rc-' + randomBytes(8).toString('hex');
const LOBSTER_TOKEN = 'lb-' + randomBytes(8).toString('hex');
let seen = { raccoon: null, lobster: null };

const sse = (...frames) => frames.map(f => `data: ${JSON.stringify(f)}\n\n`).join('') + 'data: [DONE]\n\n';
const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    if (req.url === '/api/web/llm/v2/chat/completions') {
      seen.raccoon = { headers: req.headers, body: raw ? JSON.parse(raw) : null };
      res.setHeader('content-type', 'text/event-stream');
      return res.end(sse(
        { choices: [{ delta: { content: 'raccoon' } }] },
        { choices: [{ delta: {}, finish_reason: 'stop' }] },
      ));
    }
    if (req.url === '/api/proxy/v1/chat/completions') {
      seen.lobster = { headers: req.headers, body: raw ? JSON.parse(raw) : null };
      res.setHeader('content-type', 'text/event-stream');
      return res.end(sse(
        { choices: [{ delta: { content: 'lobster' } }] },
        { choices: [{ delta: {}, finish_reason: 'stop' }] },
      ));
    }
    res.statusCode = 404;
    res.end('{}');
  });
});
const listen = server => new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server.address().port)));

try {
  const upstreamPort = await listen(upstream);
  const reserve = createServer();
  const port = await listen(reserve);
  await new Promise(resolve => reserve.close(resolve));
  const base = `http://127.0.0.1:${port}`;
  const adminToken = randomBytes(32).toString('hex');
  const child = spawn(exe, [
    '--port', String(port), '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key'),
    '--plugin-dir', pluginDir,
  ], { env: { ...process.env, GATEWAY_ADMIN_TOKEN: adminToken }, stdio: ['ignore', 'pipe', 'pipe'] });
  children.add(child);
  let output = '';
  child.stdout.on('data', b => (output += b));
  child.stderr.on('data', b => (output += b));
  for (let i = 0; i < 200; i++) {
    if (child.exitCode !== null) throw new Error(output);
    try { if ((await fetch(base + '/healthz')).ok) break; } catch { /* wait */ }
    await new Promise(r => setTimeout(r, 80));
  }
  const admin = { 'x-gateway-admin': adminToken, 'content-type': 'application/json' };
  const api = async (path, method = 'GET', bodyData) => {
    const response = await fetch(base + '/api/v1' + path, {
      method, headers: admin,
      body: bodyData === undefined ? undefined : JSON.stringify(bodyData),
    });
    const text = await response.text();
    let value = null;
    try { value = text ? JSON.parse(text) : null; } catch { value = text; }
    return { status: response.status, value };
  };

  const plugins = (await api('/plugins')).value;
  assert.deepEqual(plugins.skipped, [], 'both manifests must load');
  for (const id of ['raccoon', 'lobster']) {
    const plugin = plugins.plugins.find(p => p.id === id);
    assert.ok(plugin && plugin.runnable, `${id}: ${JSON.stringify(plugin)}`);
  }
  pass('the Raccoon and Lobster manifests load as runnable adapters');

  const key = await api('/keys', 'POST', { label: 'k' });
  assert.equal(key.status, 201);
  const chat = (model, sourceId) => fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({ model: `${model}@${sourceId}`, stream: true, messages: [{ role: 'user', content: 'hi' }] }),
  });

  const raccoonSource = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'raccoon', base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    provider_id: 'raccoon', implementation_id: 'raccoon', enabled: true, allow_private: true,
    models: ['sn-glm-5-3'], secret: RACCOON_TOKEN,
  });
  assert.equal(raccoonSource.status, 201, JSON.stringify(raccoonSource.value));
  const raccoonResponse = await chat('sn-glm-5-3', raccoonSource.value.id);
  const raccoonText = await raccoonResponse.text();
  assert.equal(raccoonResponse.status, 200, raccoonText);

  assert.equal(seen.raccoon.headers.authorization, `Bearer ${RACCOON_TOKEN}`);
  assert.equal(seen.raccoon.headers['x-client-platform'], 'desktop-windows');
  assert.equal(seen.raccoon.headers['x-client-version'], 'v1.0.35');
  assert.ok(seen.raccoon.headers['user-agent'].startsWith('Raccoon Work/1.0.35'));
  assert.equal(seen.raccoon.body.model, 'sn-glm-5-3');
  pass('Raccoon sends the bearer token and both required client headers');

  const lobsterSource = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'lobster', base_url: `http://127.0.0.1:${upstreamPort}/api/proxy/v1`, auth_kind: 'api_key',
    provider_id: 'lobster', implementation_id: 'lobster', enabled: true, allow_private: true,
    models: ['glm-5.3'], secret: LOBSTER_TOKEN,
  });
  assert.equal(lobsterSource.status, 201, JSON.stringify(lobsterSource.value));
  const lobsterResponse = await chat('glm-5.3', lobsterSource.value.id);
  const lobsterText = await lobsterResponse.text();
  assert.equal(lobsterResponse.status, 200, lobsterText);

  assert.equal(seen.lobster.headers.authorization, `Bearer ${LOBSTER_TOKEN}`);
  assert.equal(seen.lobster.body.model, 'glm-5.3');
  pass('Lobster relays over the proxy prefix with the exact lowercase model name');

  assert.ok(lobsterText.includes('"content":"lobster"'), lobsterText);
  assert.ok(lobsterText.trimEnd().endsWith('data: [DONE]'), lobsterText);
  pass('the relayed stream is forwarded as SSE and ends with one [DONE]');

  console.log(`RESULT ${checks} Raccoon/Lobster checks passed`);
} finally {
  for (const child of children) {
    if (child.exitCode === null) {
      const exited = new Promise(resolve => child.once('exit', resolve));
      child.kill();
      await exited;
    }
  }
  await new Promise(resolve => upstream.close(resolve));
  await rm(dir, { recursive: true, force: true });
}
