// Onboards a "client reverse proxy" upstream through a declarative plugin
// manifest alone: no core route change, no adapter code. The mock upstream
// speaks /api/models + /api/chat with an X-Api-Key header, the shape the
// example manifest declares, proving the whole path works end to end.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';
import { fileURLToPath } from 'node:url';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const root = join(fileURLToPath(new URL('.', import.meta.url)), '..');
const pluginDir = join(root, 'examples', 'plugins');
const dir = await mkdtemp(join(tmpdir(), 'gateway-reverse-proxy-'));
const token = randomBytes(32).toString('hex');
const proxyKey = 'proxy-key-' + randomBytes(8).toString('hex');
const children = new Set();
const hits = [];
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const mock = createServer((req, res) => {
  hits.push({ path: req.url, key: req.headers['x-api-key'] ?? null, auth: req.headers.authorization ?? null });
  if (req.url === '/api/models') {
    if (req.headers['x-api-key'] !== proxyKey) {
      res.statusCode = 401;
      return res.end(JSON.stringify({ error: { code: 'invalid_key' } }));
    }
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({ object: 'list', data: [{ id: 'proxy-model' }] }));
  }
  if (req.url === '/api/chat') {
    if (req.headers['x-api-key'] !== proxyKey) {
      res.statusCode = 401;
      return res.end(JSON.stringify({ error: { code: 'invalid_key' } }));
    }
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({
      choices: [{ index: 0, finish_reason: 'stop', message: { role: 'assistant', content: 'proxy ok' } }],
    }));
  }
  res.statusCode = 404;
  res.end('{}');
});
const listen = server => new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server.address().port)));

try {
  const mockPort = await listen(mock);
  const reserve = createServer();
  const port = await listen(reserve);
  await new Promise(resolve => reserve.close(resolve)); // free the port for gatewayd
  const base = `http://127.0.0.1:${port}`;
  const child = spawn(exe, [
    '--port', String(port),
    '--data-dir', join(dir, 'data'),
    '--key-file', join(dir, 'key'),
    '--plugin-dir', pluginDir,
  ], { env: { ...process.env, GATEWAY_ADMIN_TOKEN: token }, stdio: ['ignore', 'pipe', 'pipe'] });
  children.add(child);
  let output = '';
  child.stdout.on('data', b => output += b);
  child.stderr.on('data', b => output += b);
  for (let i = 0; i < 150; i++) {
    if (child.exitCode !== null) throw new Error(output);
    try { if ((await fetch(base + '/healthz')).ok) break; } catch { /* wait */ }
    await new Promise(r => setTimeout(r, 80));
  }

  const admin = { 'x-gateway-admin': token, 'content-type': 'application/json' };
  const api = async (path, method = 'GET', body) => {
    const r = await fetch(base + '/api/v1' + path, {
      method, headers: admin,
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(20000),
    });
    const text = await r.text();
    return { status: r.status, value: text ? JSON.parse(text) : null };
  };

  // 1. The manifest shows up as a runnable adapter next to the builtin one.
  const plugins = await api('/plugins');
  const custom = plugins.value.plugins.find(p => p.id === 'client-reverse-proxy');
  assert.ok(custom, 'client-reverse-proxy manifest was not loaded');
  assert.equal(custom.runnable, true, JSON.stringify(custom));
  assert.equal(custom.protocol_profile.chat_path, 'api/chat');
  pass('declarative reverse-proxy manifest loads as a runnable adapter');

  // 2. A source bound to it probes the proxy through its own paths + header.
  const created = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party', capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: '已有客户端反代', provider_id: 'client-reverse-proxy', implementation_id: 'client-reverse-proxy',
    base_url: `http://127.0.0.1:${mockPort}`,
    auth_kind: 'api_key', secret: proxyKey, models: ['proxy-model'], enabled: true, allow_private: true,
  });
  assert.equal(created.status, 201, JSON.stringify(created.value));
  const id = created.value.id;
  const synced = await api(`/provider-connections/${id}/sync`, 'POST', {});
  assert.equal(synced.status, 200, JSON.stringify(synced.value));
  assert.ok(synced.value.some(m => m.model === 'proxy-model'), JSON.stringify(synced.value));
  const seenCatalog = hits.find(h => h.path === '/api/models');
  assert.ok(seenCatalog, 'sync must ride the manifest models path');
  assert.equal(seenCatalog.key, proxyKey, 'catalogue sync must send the custom auth header');
  pass('catalogue sync rides the manifest paths and custom auth header');

  // 3. A client chat call goes through and arrives with the declared header.
  const chat = await fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: 'Bearer unused-admin', 'content-type': 'application/json' },
    body: JSON.stringify({ model: 'proxy-model', messages: [{ role: 'user', content: 'hi' }] }),
  }).catch(() => null);
  // Client auth needs a real access key; create one via the admin API first.
  const key = await api('/keys', 'POST', { label: 'agent' });
  assert.equal(key.status, 201, JSON.stringify(key.value));
  const chatOk = await fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({ model: `proxy-model@${id}`, messages: [{ role: 'user', content: 'hi' }] }),
    signal: AbortSignal.timeout(20000),
  });
  const raw = await chatOk.text();
  assert.equal(chatOk.status, 200, raw);
  const completion = JSON.parse(raw);
  assert.equal(completion.choices[0].message.content, 'proxy ok');
  pass('client chat completes through the reverse-proxy connection');

  // 4. The proxy saw the declared header, never a Bearer credential.
  const chatHit = hits.find(h => h.path === '/api/chat');
  assert.equal(chatHit.key, proxyKey);
  assert.equal(chatHit.auth, null);
  pass('credential travels in X-Api-Key exactly as the manifest declares');

  // 5. No request ever hit OpenAI stock paths on this proxy.
  assert.ok(!hits.some(h => h.path.startsWith('/v1/') || h.path.startsWith('/models')));
  pass('manifest paths fully replace the stock OpenAI paths');

  console.log(`RESULT ${checks} reverse-proxy onboarding checks passed`);
} finally {
  for (const child of children) {
    if (child.exitCode === null) {
      const exited = new Promise(resolve => child.once('exit', resolve));
      child.kill();
      await exited;
    }
  }
  await rm(dir, { recursive: true, force: true });
  await new Promise(resolve => mock.close(resolve));
}
