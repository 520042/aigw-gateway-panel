// Trae SOLO adapter: custom auth scheme, private envelope, custom SSE events.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-trae-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const NL = String.fromCharCode(10);
const JWT = 'jwt-' + randomBytes(8).toString('hex');
let seen = {};
let mode = 'ok';

const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    seen = {
      path: req.url,
      auth: req.headers.authorization ?? null,
      headers: req.headers,
      body: raw ? JSON.parse(raw) : null,
    };
    // Business errors are delivered with HTTP 200, so the status is useless.
    res.statusCode = 200;
    res.setHeader('content-type', 'text/event-stream');
    let out = '';
    if (mode === 'business-error') {
      out += 'event: error' + NL + 'data: ' + JSON.stringify({ code: 4100, message: 'invalid token' }) + NL + NL;
      return res.end(out);
    }
    const event = (name, payload) => {
      out += 'event: ' + name + NL + 'data: ' + JSON.stringify(payload) + NL + NL;
    };
    // `response` is the whole answer so far, not a delta: the reference assigns
    // it over the accumulated text. A fixture that sends deltas would let a
    // delta-concatenating implementation pass while real traffic repeats itself.
    event('output', { response: 'Hel', reasoning_content: 'think' });
    event('output', { response: 'Hello' });
    event('token_usage', { usage: { prompt_tokens: 12, output_tokens: 3 } });
    event('done', { finish_reason: 'stop' });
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
  assert.deepEqual(plugins.skipped, [], 'the Trae manifest must load');
  const coze = plugins.plugins.find(plugin => plugin.id === 'coze');
  console.log('COZE:', JSON.stringify({runnable: coze?.runnable, reason: coze?.unavailable_reason})); assert.ok(coze && coze.runnable, JSON.stringify(coze));
  pass('the Trae manifest loads as a runnable adapter');

  const source = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'coze', base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    provider_id: 'trae', implementation_id: 'trae', enabled: true, allow_private: true, models: ['GLM-5.3'],
    secret: JWT,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const key = await api('/keys', 'POST', { label: 'k' });
  assert.equal(key.status, 201);
  const chat = () => fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({
      model: `GLM-5.3@${source.value.id}`,
      messages: [{ role: 'user', content: 'hi' }],
    }),
  });

  const response = await chat();
  const body = await response.text();
  assert.equal(response.status, 200, body);
  // The adapter emits Cloud-IDE-JWT and the SOLO envelope.
  assert.equal(seen.body.function, 'solo_work_lite');
  assert.equal(seen.body.config_name, 'GLM-5.3');
  assert.equal(seen.body.messages[0].content[0].text, 'hi');
  assert.equal(seen.auth, `Cloud-IDE-JWT ${JWT}`);
  assert.equal(seen.path, '/api/agent/v3/llm_utils_chat');
  pass('the custom auth scheme and SOLO envelope are placed correctly');

  // The upstream gates on a whole official-client identity group. Checking only
  // the auth header would pass while a real call fails, so every header the
  // reference records as required is asserted here.
  const header = name => seen.headers[name];
  assert.equal(header('x-cloudide-token'), JWT);
  assert.equal(header('x-ide-token'), JWT);
  assert.equal(header('x-app-id'), '6eefa01c-1036-4c7e-9ca5-d891f63bfcd8');
  assert.equal(header('x-ide-version'), '0.1.52');
  assert.equal(header('x-ide-version-code'), '20260811');
  assert.equal(header('x-app-version-code'), '20260811');
  assert.equal(header('x-ide-version-type'), 'stable');
  assert.equal(header('x-device-type'), 'macos');
  assert.equal(header('x-device-brand'), 'Apple');
  assert.equal(header('request-traffic-type'), 'prod');
  assert.ok(header('user-agent').startsWith('Trae/0.1.52'), header('user-agent'));
  pass('the full official-client header group is sent, not just the auth header');

  const parsed = JSON.parse(body);
  assert.equal(parsed.choices[0].message.content, 'Hello', body);
  assert.equal(parsed.choices[0].finish_reason, 'stop');
  assert.equal(parsed.usage.prompt_tokens, 12);
  assert.equal(parsed.usage.completion_tokens, 3);
  pass('a completed frame replaces deltas and usage is preserved');

  // The decisive case: upstream answers HTTP 200 with a business error. A
  // status-only check would return an empty successful answer.
  mode = 'business-error';
  const failed = await chat();
  const failedBody = await failed.text();
  assert.notEqual(failed.status, 200, failedBody);
  pass('a business error inside HTTP 200 is reported as a failure');

  console.log(`RESULT ${checks} Trae checks passed`);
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
