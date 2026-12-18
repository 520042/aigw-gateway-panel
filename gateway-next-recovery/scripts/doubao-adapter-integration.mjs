// Doubao: derived query identity, Cookie credential, nested event_data SSE.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-doubao-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const COOKIE = 'sessionid=' + randomBytes(12).toString('hex');
let seen = { query: null, cookie: null, ua: null, body: null };

const sse = (...frames) => frames.map(f => `data: ${JSON.stringify(f)}\n\n`).join('');
const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    const url = new URL(req.url, 'http://127.0.0.1');
    if (url.pathname === '/samantha/chat/completion') {
      seen.query = url.searchParams;
      seen.cookie = req.headers.cookie ?? null;
      seen.ua = req.headers['user-agent'] ?? null;
      seen.body = raw ? JSON.parse(raw) : null;
      res.setHeader('content-type', 'text/event-stream');
      const inner = (contentType, text) => JSON.stringify({
        message: { content_type: contentType, content: JSON.stringify({ text }) },
      });
      return res.end(sse(
        { event_type: 2001, event_data: inner(2008, 'INTERNAL_THOUGHT') },
        { event_type: 2001, event_data: inner(10000, 'Hello') },
        { event_type: 2001, event_data: inner(2001, ' world') },
        { event_type: 2002, event_data: '{}' },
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
  assert.deepEqual(plugins.skipped, [], 'the Doubao manifest must load');
  const plugin = plugins.plugins.find(p => p.id === 'doubao');
  assert.ok(plugin && plugin.runnable, JSON.stringify(plugin));
  pass('the Doubao manifest loads as a runnable adapter');

  const source = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'doubao', base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    provider_id: 'doubao', implementation_id: 'doubao', enabled: true, allow_private: true, models: ['doubao-think'], secret: COOKIE,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const key = await api('/keys', 'POST', { label: 'k' });
  assert.equal(key.status, 201);

  const response = await fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({
      model: `doubao-think@${source.value.id}`,
      messages: [
        { role: 'user', content: 'question one' },
        { role: 'assistant', content: 'answer one' },
        { role: 'user', content: 'question two' },
      ],
    }),
  });
  const text = await response.text();
  assert.equal(response.status, 200, text);

  assert.equal(seen.query.get('samantha_web'), '1');
  assert.equal(seen.query.get('aid'), '497858');
  assert.equal(seen.query.get('device_platform'), 'web');
  const device = seen.query.get('device_id');
  assert.match(device, /^[0-9]{19}$/);
  assert.equal(seen.query.get('web_id'), device);
  pass('derived 19-digit device identity and protocol query reach upstream');

  assert.equal(seen.cookie, COOKIE);
  assert.ok(seen.ua.includes('Chrome'));
  pass('the login Cookie is sent as a Cookie header');

  assert.equal(seen.body.conversation_id, '0');
  assert.equal(seen.body.completion_option.need_create_conversation, true);
  assert.equal(seen.body.completion_option.use_deep_think, true);
  assert.equal(seen.body.ext.use_deep_think, '1');
  const prompt = JSON.parse(seen.body.messages[0].content).text;
  assert.ok(prompt.includes('question one') && prompt.includes('answer one') && prompt.includes('question two'), prompt);
  pass('the whole dialogue is flattened into one message with thinking enabled');

  const parsed = JSON.parse(text);
  assert.equal(parsed.choices[0].message.content, 'Hello world');
  assert.ok(!JSON.stringify(parsed).includes('INTERNAL_THOUGHT'), 'thought frames must not be answers');
  pass('nested event_data is decoded; thought frames are excluded');

  console.log(`RESULT ${checks} Doubao checks passed`);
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
