import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-observability-'));
const token = randomBytes(32).toString('hex');
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const mock = createServer(async (req, res) => {
  for await (const _ of req) { /* drain */ }
  res.setHeader('content-type', 'application/json');
  if (req.method === 'GET') return res.end(JSON.stringify({ object: 'list', data: [{ id: 'm1' }] }));
  res.end(JSON.stringify({ object: 'chat.completion', choices: [{ index: 0, message: { role: 'assistant', content: 'ok' }, finish_reason: 'stop' }] }));
});
const listen = server => new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server.address().port)));
async function freePort() {
  const probe = createServer();
  const port = await listen(probe);
  await new Promise(resolve => probe.close(resolve));
  return port;
}

try {
  const mockPort = await listen(mock);
  const port = await freePort();
  const base = `http://127.0.0.1:${port}`;
  const child = spawn(exe, ['--port', String(port), '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key')], {
    env: { ...process.env, GATEWAY_ADMIN_TOKEN: token }, stdio: ['ignore', 'pipe', 'pipe'],
  });
  children.add(child);
  let output = '';
  child.stdout.on('data', bytes => output += bytes);
  child.stderr.on('data', bytes => output += bytes);
  for (let i = 0; i < 150; i++) {
    if (child.exitCode !== null) throw new Error(output);
    try { if ((await fetch(base + '/healthz')).ok) break; } catch { /* wait */ }
    await new Promise(resolve => setTimeout(resolve, 80));
  }

  const admin = { headers: { 'x-gateway-admin': token } };
  async function api(path, method = 'GET', body) {
    const response = await fetch(base + '/api/v1' + path, {
      method,
      headers: { 'x-gateway-admin': token, ...(body === undefined ? {} : { 'content-type': 'application/json' }) },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(20000),
    });
    const text = await response.text();
    return { status: response.status, text, value: text.startsWith('{') || text.startsWith('[') ? JSON.parse(text) : text };
  }

  // Metrics must require admin auth: source/key counts are business data.
  let r = await fetch(base + '/api/v1/metrics');
  assert.equal(r.status, 401);
  pass('metrics endpoint is admin-only');

  r = await fetch(base + '/api/v1/metrics', admin);
  assert.equal(r.status, 200);
  const type = r.headers.get('content-type') ?? '';
  assert.match(type, /text\/plain/);
  const text = await r.text();
  for (const metric of [
    'gateway_uptime_seconds',
    'gateway_requests_total',
    'gateway_requests_failed',
    'gateway_requests_cancelled',
    'gateway_plugin_unavailable',
    'gateway_sources',
    'gateway_sources_enabled',
  ]) {
    assert.ok(text.includes(metric), `missing ${metric}`);
  }
  pass('prometheus exposition includes the expected metric families');
  assert.ok(!text.includes('{'), 'no label blocks means no user data can leak');
  pass('metrics carry no labels');

  // Generate traffic, then confirm the counters move.
  r = await api('/sources', 'POST', {
    name: 'obs', base_url: `http://127.0.0.1:${mockPort}/v1`, auth_kind: 'none',
    models: ['m1'], enabled: true, allow_private: true,
  });
  assert.equal(r.status, 201, r.text);
  const key = await api('/keys', 'POST', { label: 'obs' });
  assert.equal(key.status, 201);
  const client = async () => {
    const response = await fetch(base + '/v1/chat/completions', {
      method: 'POST',
      headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
      body: JSON.stringify({ model: 'm1', messages: [{ role: 'user', content: 'x' }] }),
    });
    return response.status;
  };
  assert.equal(await client(), 200);
  assert.equal(await client(), 200);
  r = await fetch(base + '/api/v1/metrics', admin);
  const after = await r.text();
  const value = name => Number(after.match(new RegExp(`^${name} (\\d+)$`, 'm'))?.[1] ?? -1);
  assert.equal(value('gateway_requests_total'), 2);
  assert.equal(value('gateway_sources'), 1);
  assert.equal(value('gateway_sources_enabled'), 1);
  pass('counters reflect real traffic');

  // Uptime is monotonic and present.
  assert.ok(value('gateway_uptime_seconds') >= 0);
  pass('uptime is exposed');

  const stopped = new Promise(resolve => { child.once('exit', resolve); child.kill(); });
  await stopped;
  children.delete(child);
  console.log(`RESULT ${checks} observability checks passed`);
} finally {
  for (const child of children) {
    if (child.exitCode === null) {
      const exited = new Promise(resolve => child.once('exit', resolve));
      child.kill();
      await exited;
    }
  }
  await new Promise(resolve => mock.close(resolve));
  await rm(dir, { recursive: true, force: true });
}
