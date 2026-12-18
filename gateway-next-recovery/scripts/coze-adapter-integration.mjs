// Coze adapter: bot id as model, and business errors hidden inside HTTP 200.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-coze-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const NL = String.fromCharCode(10);
const PAT = 'pat-' + randomBytes(6).toString('hex');
const USER = 'user-' + randomBytes(4).toString('hex');
let seen = {};
let mode = 'ok';

const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    seen = {
      path: req.url,
      headers: Object.fromEntries(
      Object.entries(req.headers).map(([k, v]) => [k.toLowerCase(), v])
    ),
      body: raw ? JSON.parse(raw) : null,
    };
    // Business errors are delivered with HTTP 200, so the status is useless.
    res.statusCode = 200;
    res.setHeader('content-type', 'text/event-stream');
    let out = '';
    if (mode === 'business-error') {
      out += 'data: ' + JSON.stringify({ code: 4100, msg: 'invalid token' }) + NL + NL;
      return res.end(out);
    }
    const event = (name, payload) => {
      out += 'event: ' + name + NL + 'data: ' + JSON.stringify(payload) + NL + NL;
    };
    event('conversation.message.delta', {
      msg_type: 'answer',
      content: 'Hel',
    });
    event('conversation.message.delta', {
      msg_type: 'answer',
      content: 'lo',
    });
    // A completed frame carries the WHOLE answer so far. If treated as another
    // delta the answer would come out "HelLoHello".
    event('conversation.message.completed', {
      msg_type: 'answer',
      content: 'Hello',
    });
    event('conversation.chat.completed', {
      usage: { token_count: 20, input_count: 12, output_count: 8 },
    });
    res.end(out);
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
  const api = async (path, method = 'GET', body) => {
    const response = await fetch(base + '/api/v1' + path, {
      method, headers: admin, body: body === undefined ? undefined : JSON.stringify(body),
    });
    const text = await response.text();
    let value = null;
    try { value = text ? JSON.parse(text) : null; } catch { value = text; }
    return { status: response.status, value };
  };

  const plugins = (await api('/plugins')).value;
  assert.deepEqual(plugins.skipped, [], 'the Coze manifest must load');
  const coze = plugins.plugins.find(plugin => plugin.id === 'coze');
  console.log('COZE:', JSON.stringify({runnable: coze?.runnable, reason: coze?.unavailable_reason})); assert.ok(coze && coze.runnable, JSON.stringify(coze));
  pass('the Coze manifest loads as a runnable adapter');

  const source = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'coze', base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    provider_id: 'coze', implementation_id: 'coze', enabled: true, allow_private: true, models: ['bot:12345'],
    secret: `${PAT}:${USER}`,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const key = await api('/keys', 'POST', { label: 'k' });
  assert.equal(key.status, 201);
  const chat = () => fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({
      model: `bot:12345@${source.value.id}`,
      messages: [{ role: 'user', content: 'hi' }],
    }),
  });

  const response = await chat();
  const body = await response.text();
  assert.equal(response.status, 200, body);
  // The bot id came from the model name and the user id from the credential.
  assert.equal(seen.body.bot_id, '12345', JSON.stringify(seen.body));
  assert.equal(seen.body.user_id, USER);
  assert.equal(seen.headers.authorization, `Bearer ${PAT}:${USER}`);  // Full header gate — see HEADER-ASSERTION-AUDIT-2026-11-24.md.
  {
    const h = seen.headers;
    assert.equal(h['content-type'], 'application/json', JSON.stringify(h));
    assert.equal(h.accept, 'text/event-stream', JSON.stringify(h));
    assert.match(h['user-agent'] ?? '', /Mozilla\/5\.0 .*Chrome\/145/, JSON.stringify(h));
  }

  assert.equal(seen.path, '/v3/chat');
  pass('the model is the bot id and PAT/user-id are placed correctly');

  const parsed = JSON.parse(body);
  assert.equal(parsed.choices[0].message.content, 'Hello', body);
  assert.equal(parsed.choices[0].finish_reason, 'stop');
  assert.equal(parsed.usage.prompt_tokens, 12);
  assert.equal(parsed.usage.completion_tokens, 8);
  pass('a completed frame replaces deltas and usage is preserved');

  // The decisive case: upstream answers HTTP 200 with a business error. A
  // status-only check would return an empty successful answer.
  mode = 'business-error';
  const failed = await chat();
  const failedBody = await failed.text();
  assert.notEqual(failed.status, 200, failedBody);
  pass('a business error inside HTTP 200 is reported as a failure');

  console.log(`RESULT ${checks} Coze checks passed`);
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
