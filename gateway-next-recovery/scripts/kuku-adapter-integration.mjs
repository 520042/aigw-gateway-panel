// Kuku: two id allocations on one endpoint, sendmsg envelope, SSE answer.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-kuku-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const BDUSS = randomBytes(12).toString('hex');
const STOKEN = randomBytes(12).toString('hex');
const CHAT_ID = 'chat-' + randomBytes(4).toString('hex');
const REPLY_ID = 'reply-' + randomBytes(4).toString('hex');
let seen = { allocs: 0, sendmsg: null, sse: null, cookie: null, queries: [], modelList: 0 };

const sse = (...frames) => frames.map(f => `data: ${JSON.stringify(f)}\n\n`).join('');
const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    const url = new URL(req.url, 'http://127.0.0.1');
    seen.cookie = req.headers.cookie ?? seen.cookie;
    if (url.pathname === '/wenchain/genflow/idallochstr') {
      seen.allocs++;
      seen.queries.push(url.searchParams);
      res.setHeader('content-type', 'application/json');
      // Same endpoint: first call returns chat_id, second query_id.
      return res.end(JSON.stringify({
        status: { code: 0 },
        data: seen.allocs === 1 ? { chat_id: CHAT_ID } : { query_id: REPLY_ID },
      }));
    }
    if (url.pathname === '/wenchain/genflowpro/sendmsg') {
      seen.sendmsg = raw ? JSON.parse(raw) : null;
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ status: { code: 0 }, data: {} }));
    }
    if (url.pathname === '/wenchain/genflowpro/model/list') {
      seen.modelList++;
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ status: { code: 0 }, data: { models: [] } }));
    }
    if (url.pathname === '/wenchain/genflowpro/sse/getchatcontent') {
      seen.sse = raw ? JSON.parse(raw) : null;
      res.setHeader('content-type', 'text/event-stream');
      return res.end(sse(
        { type: 'THINKING_BLOCK_DELTA', data: { delta: 'INTERNAL_THOUGHT' } },
        { type: 'TEXT_BLOCK_DELTA', data: { delta: 'Hello' } },
        { type: 'TEXT_BLOCK_DELTA', data: { delta: ' kuku' } },
        { type: 'MODEL_CALL_END', data: { input_tokens: 7, output_tokens: 3, finished_reason: 'completed' } },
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
  assert.deepEqual(plugins.skipped, [], 'the Kuku manifest must load');
  const plugin = plugins.plugins.find(p => p.id === 'kuku');
  assert.ok(plugin && plugin.runnable, JSON.stringify(plugin));
  pass('the Kuku manifest loads as a runnable adapter');

  const source = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'kuku', base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    provider_id: 'kuku', implementation_id: 'kuku', enabled: true, allow_private: true, models: ['kuku'],
    secret: `BDUSS=${BDUSS}; STOKEN=${STOKEN}`,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const key = await api('/keys', 'POST', { label: 'k' });
  assert.equal(key.status, 201);

  const response = await fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({
      model: `kuku@${source.value.id}`,
      messages: [{ role: 'user', content: 'hi' }],
    }),
  });
  const text = await response.text();
  assert.equal(response.status, 200, text);

  assert.equal(seen.allocs, 2, 'the same allocation endpoint is called twice');
  assert.equal(seen.cookie, `BDUSS=${BDUSS}; STOKEN=${STOKEN}; gfprotpl=genflowpro`);
  pass('both ids are allocated from one endpoint with the Cookie credential');

  const first = seen.queries[0];
  assert.equal(first.get('app_id'), '123971023');
  assert.equal(first.get('clienttype'), '401');
  assert.equal(first.get('version'), '1.6.5.130');
  assert.ok(first.get('logid'));
  pass('protocol query parameters accompany every hop');

  assert.equal(seen.sendmsg.sub_type, 'chat_create');
  assert.equal(seen.sendmsg.session_id, CHAT_ID);
  assert.equal(seen.sendmsg.reply_id, REPLY_ID);
  assert.equal(seen.sendmsg.v, 'cd1755270722192e4536f605');
  assert.equal(seen.sendmsg.data.text, 'hi');
  assert.equal(seen.sendmsg.data.model_name, 'kuku');
  pass('the sendmsg envelope carries both allocated ids and the prompt');

  assert.equal(seen.sse.session_id, CHAT_ID);
  assert.equal(seen.sse.reply_id, REPLY_ID);
  assert.equal(seen.sse.text, 'hi');
  pass('the SSE hop reuses the same session and reply ids');

  const parsed = JSON.parse(text);
  assert.equal(parsed.choices[0].message.content, 'Hello kuku');
  assert.equal(parsed.choices[0].finish_reason, 'stop');
  assert.equal(parsed.usage.prompt_tokens, 7);
  assert.equal(parsed.usage.completion_tokens, 3);
  assert.ok(!JSON.stringify(parsed).includes('INTERNAL_THOUGHT'), 'thought frames must not be answers');
  pass('text frames assemble the answer with real usage; thought is excluded');

  console.log(`RESULT ${checks} Kuku checks passed`);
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
