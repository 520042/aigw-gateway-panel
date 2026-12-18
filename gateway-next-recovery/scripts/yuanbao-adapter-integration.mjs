// Yuanbao: conversation-create hop, path id substitution, think/text frames.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-yuanbao-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const HY_USER = randomBytes(8).toString('hex');
const HY_TOKEN = randomBytes(12).toString('hex');
const CONV = 'conv-' + randomBytes(4).toString('hex');
let seen = { create: null, chatPath: null, cookie: null, body: null };

const sse = (...frames) => frames.map(f => `event: message\ndata: ${JSON.stringify(f)}\n\n`).join('');
const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    if (req.url === '/api/user/agent/conversation/create') {
      seen.create = raw ? JSON.parse(raw) : null;
      seen.cookie = req.headers.cookie ?? null;
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ id: CONV }));
    }
    if (req.url === `/api/chat/${CONV}`) {
      seen.chatPath = req.url;
      seen.body = raw ? JSON.parse(raw) : null;
      res.setHeader('content-type', 'text/event-stream');
      return res.end(sse(
        { type: 'think', content: 'INTERNAL_THOUGHT' },
        { type: 'text', msg: 'Hello' },
        { type: 'text', msg: ' world' },
        { type: 'other', stopReason: 'stop' },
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
  assert.deepEqual(plugins.skipped, [], 'the Yuanbao manifest must load');
  const plugin = plugins.plugins.find(p => p.id === 'yuanbao');
  assert.ok(plugin && plugin.runnable, JSON.stringify(plugin));
  pass('the Yuanbao manifest loads as a runnable adapter');

  const cookie = `unrelated=drop; hy_user=${HY_USER}; hy_token=${HY_TOKEN}`;
  const source = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'yuanbao', base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    provider_id: 'yuanbao', implementation_id: 'yuanbao', enabled: true, allow_private: true, models: ['yuanbao-r1'], secret: cookie,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const key = await api('/keys', 'POST', { label: 'k' });
  assert.equal(key.status, 201);

  const response = await fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({
      model: `yuanbao-r1@${source.value.id}`,
      messages: [
        { role: 'user', content: 'first' },
        { role: 'assistant', content: 'reply' },
      ],
    }),
  });
  const text = await response.text();
  assert.equal(response.status, 200, text);

  assert.equal(seen.create.agentId, 'naQivTmsDa');
  assert.equal(seen.chatPath, `/api/chat/${CONV}`);
  pass('the conversation is created and its id becomes the chat path');

  assert.equal(seen.cookie, `hy_source=web; hy_user=${HY_USER}; hy_token=${HY_TOKEN}`);
  assert.ok(!seen.cookie.includes('unrelated='), 'unrelated cookies must not be forwarded');
  pass('only hy_user/hy_token are rebuilt into the Cookie header');

  assert.equal(seen.body.chatModelId, 'deep_seek');
  assert.ok(seen.body.prompt.startsWith('first'), seen.body.prompt);
  assert.ok(seen.body.prompt.includes('#[assistant]'));
  pass('the prompt is flattened with labelled turns and the R1 model id');

  const parsed = JSON.parse(text);
  assert.equal(parsed.choices[0].message.content, 'Hello world');
  assert.ok(!JSON.stringify(parsed).includes('INTERNAL_THOUGHT'), 'think frames must not be answers');
  pass('think frames are excluded and text frames assemble the answer');

  console.log(`RESULT ${checks} Yuanbao checks passed`);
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
