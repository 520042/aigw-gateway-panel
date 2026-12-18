// Devin task adapter: POST /sessions, poll GET /sessions/{id}, return last devin_message.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-devin-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const TOKEN = 'devin-tok-' + randomBytes(6).toString('hex');
let seen = { start: null, polls: 0, pollPath: null };
let mode = 'ok';
let sessionId = 'ses_' + randomBytes(4).toString('hex');
let body = '';

const reply = (id, status, message) => ({
  session_id: id,
  status_enum: status,
  messages: [
    { type: 'devin_message', message: 'earlier draft' },
    { type: 'devin_message', message },
  ],
});

const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    res.setHeader('content-type', 'application/json');
    if (req.method === 'POST' && req.url === '/sessions') {
      seen.start = { headers: Object.fromEntries(
      Object.entries(req.headers).map(([k, v]) => [k.toLowerCase(), v])
    ), body: raw ? JSON.parse(raw) : null };
      return res.end(JSON.stringify({ session_id: sessionId, status_enum: 'working' }));
    }
    if (req.method === 'GET' && req.url === `/sessions/${sessionId}`) {
      seen.polls++;
      seen.pollPath = req.url;
      if (mode === 'error') {
        return res.end(JSON.stringify({ session_id: sessionId, status_enum: 'error', messages: [] }));
      }
      if (seen.polls < 3) {
        return res.end(JSON.stringify({ session_id: sessionId, status_enum: 'working', messages: [] }));
      }
      return res.end(JSON.stringify(reply(sessionId, 'finished', 'Implemented and tested.')));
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
  assert.deepEqual(plugins.skipped, [], 'the Devin manifest must load');
  const plugin = plugins.plugins.find(p => p.id === 'devin');
  assert.ok(plugin && plugin.runnable, JSON.stringify(plugin));
  pass('the Devin manifest loads as a runnable task adapter');

  const source = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'devin', base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    provider_id: 'devin', implementation_id: 'devin', enabled: true, allow_private: true, models: ['devin'], secret: TOKEN,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const key = await api('/keys', 'POST', { label: 'k' });
  assert.equal(key.status, 201);
  const chat = () => fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({
      model: `devin@${source.value.id}`,
      messages: [
        { role: 'system', content: 'be precise' },
        { role: 'user', content: 'implement the fix' },
      ],
    }),
  });

  const response = await chat();
  const text = await response.text();
  assert.equal(response.status, 200, text);
  assert.equal(seen.start.headers.authorization, `Bearer ${TOKEN}`);  // Full header gate — see HEADER-ASSERTION-AUDIT-2026-11-24.md.
  {
    const h = seen.start.headers;
    assert.equal(h['content-type'], 'application/json', JSON.stringify(h));
    assert.equal(h.accept, 'application/json', JSON.stringify(h));
    assert.equal(h['user-agent'], 'aigw-panel/1.0', JSON.stringify(h));
  }

  assert.ok(seen.start.body.prompt.includes('be precise'));
  assert.ok(seen.start.body.prompt.includes('implement the fix'));
  pass('the prompt is flattened into one session-start body with real auth');

  assert.equal(seen.polls, 3, JSON.stringify(seen));
  assert.equal(seen.pollPath, `/sessions/${sessionId}`);
  pass('the gateway polls the session until a terminal state');

  const parsed = JSON.parse(text);
  assert.equal(parsed.object, 'chat.completion');
  assert.equal(parsed.choices[0].message.content, 'Implemented and tested.');
  assert.equal(parsed.choices[0].finish_reason, 'stop');
  assert.ok(response.headers.get('x-gateway-request-id'));
  pass('the final devin_message becomes a normal chat completion');

  mode = 'error';
  seen.polls = 0;
  const failed = await chat();
  const failedBody = await failed.text();
  assert.notEqual(failed.status, 200, failedBody);
  assert.equal(seen.polls, 1);
  pass('a terminal error state is reported as a failure');

  console.log(`RESULT ${checks} Devin checks passed`);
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
