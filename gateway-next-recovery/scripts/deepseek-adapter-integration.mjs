// DeepSeek web protocol chain. PoW cannot be solved offline (synthetic
// challenges are unsolvable by the imported wasm), so this asserts the three
// preceding hops and that an unsolvable challenge fails closed instead of
// ever returning a fabricated success. Live PoW acceptance stays pending.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-deepseek-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const TOKEN = 'ds-' + randomBytes(6).toString('hex');
const SESSION = 'sess-' + randomBytes(4).toString('hex');
let seen = { users: 0, session: 0, challenges: 0, completion: 0, auth: null, ua: null };

const ok = (res, data) => {
  res.setHeader('content-type', 'application/json');
  res.end(JSON.stringify({ code: 0, msg: '', data: { biz_data: data } }));
};

const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    if (req.url === '/v0/users/current') {
      seen.users++;
      seen.auth = req.headers.authorization ?? null;
      seen.ua = req.headers['user-agent'] ?? null;
      return ok(res, { token: TOKEN });
    }
    if (req.url === '/v0/chat_session/create') {
      seen.session++;
      return ok(res, { id: SESSION });
    }
    if (req.url === '/v0/chat/create_pow_challenge') {
      seen.challenges++;
      // A synthetic challenge is intentionally unsolvable by the wasm solver.
      return ok(res, {
        challenge: {
          algorithm: 'DeepSeekHashV1',
          challenge: randomBytes(32).toString('hex'),
          salt: randomBytes(4).toString('hex'),
          signature: randomBytes(8).toString('hex'),
          target_path: '/api/v0/chat/completion',
          expire_at: Date.now() + 60_000,
          difficulty: 1000,
        },
      });
    }
    if (req.url === '/v0/chat/completion') {
      seen.completion++;
      return ok(res, {});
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
  assert.deepEqual(plugins.skipped, [], 'the DeepSeek manifest must load');
  const plugin = plugins.plugins.find(p => p.id === 'deepseek');
  assert.ok(plugin && plugin.runnable, JSON.stringify(plugin));
  pass('the DeepSeek manifest loads as a runnable adapter');

  const credential = JSON.stringify({ token: TOKEN });
  const source = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'deepseek', base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    provider_id: 'deepseek', implementation_id: 'deepseek', enabled: true, allow_private: true, models: ['deepseek-chat'], secret: credential,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const key = await api('/keys', 'POST', { label: 'k' });
  assert.equal(key.status, 201);

  const response = await fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({
      model: `deepseek-chat@${source.value.id}`,
      messages: [{ role: 'user', content: 'hello' }],
    }),
  });
  const text = await response.text();
  assert.notEqual(response.status, 200, 'an unsolved PoW must never become a success: ' + text);

  assert.equal(seen.users, 1, JSON.stringify(seen));
  assert.equal(seen.session, 1);
  assert.equal(seen.challenges, 3, 'three PoW attempts are expected before giving up');
  assert.equal(seen.completion, 0, 'completion must not run without a solved PoW');
  assert.equal(seen.auth, `Bearer ${TOKEN}`);
  assert.ok(seen.ua.includes('Chrome'));
  pass('token, session and PoW hops run with web-client credentials and headers');

  const parsed = JSON.parse(text);
  assert.ok(parsed.error, text);
  assert.equal(parsed.error.retryable, false);
  pass('an unsolvable challenge fails closed with a stable error, never a fake answer');

  console.log(`RESULT ${checks} DeepSeek checks passed (live PoW acceptance pending)`);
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
