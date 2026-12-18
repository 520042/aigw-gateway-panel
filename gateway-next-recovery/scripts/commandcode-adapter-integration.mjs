// Command Code adapter: NDJSON response, HTTP 200 errors, AI SDK v5 events.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-commandcode-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const NL = String.fromCharCode(10);
// The platform's keys are `user_` prefixed; the adapter rejects any other shape
// before sending, so the fixture must use the real shape.
const TOKEN = 'user_' + randomBytes(8).toString('hex');
let seen = {};
let mode = 'ok';

const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    seen = { path: req.url, auth: req.headers.authorization ?? null, body: raw ? JSON.parse(raw) : null };
    // The platform answers 200 even for business failures.
    res.statusCode = 200;
    res.setHeader('content-type', 'application/x-ndjson');
    let out = '';
    if (mode === 'business-error') {
      out += JSON.stringify({ type: 'error', errorText: 'quota exceeded' }) + NL;
      return res.end(out);
    }
    out += JSON.stringify({ type: 'reasoning-delta', text: 'thinking…' }) + NL;
    out += JSON.stringify({ type: 'text-delta', text: 'Hel' }) + NL;
    out += JSON.stringify({ type: 'text-delta', text: 'lo' }) + NL;
    out += JSON.stringify({ type: 'finish', finishReason: 'stop', usage: { promptTokens: 12, completionTokens: 3 } }) + NL;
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
  assert.deepEqual(plugins.skipped, [], 'the Command Code manifest must load');
  const plugin = plugins.plugins.find(p => p.id === 'commandcode');
  assert.ok(plugin && plugin.runnable, JSON.stringify(plugin));
  pass('the Command Code manifest loads as a runnable adapter');

  const source = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'commandcode', base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    provider_id: 'commandcode', implementation_id: 'commandcode', enabled: true, allow_private: true, models: ['claude-sonnet-5-5'], secret: TOKEN,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const key = await api('/keys', 'POST', { label: 'k' });
  assert.equal(key.status, 201);
  const chat = () => fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({
      model: `claude-sonnet-5-5@${source.value.id}`,
      messages: [
        { role: 'system', content: 'be terse' },
        { role: 'user', content: 'hi' },
      ],
    }),
  });

  const response = await chat();
  console.error('SEEN:', JSON.stringify(seen));
  const body = await response.text();
  assert.equal(response.status, 200, body);
  assert.equal(seen.path, '/alpha/generate');
  assert.equal(seen.auth, `Bearer ${TOKEN}`);
  // The system message was lifted out of `messages` and is always present.
  assert.equal(seen.body.params.system[0].text, 'be terse');
  assert.equal(seen.body.params.messages[0].role, 'user');
  assert.equal(seen.body.params.stream, true);
  pass('the SDK envelope and path reach the upstream');

  const parsed = JSON.parse(body);
  // Reasoning was excluded and text deltas were concatenated.
  assert.equal(parsed.choices[0].message.content, 'Hello', body);
  assert.equal(parsed.choices[0].finish_reason, 'stop');
  assert.equal(parsed.usage.prompt_tokens, 12);
  assert.equal(parsed.usage.completion_tokens, 3);
  pass('NDJSON events assemble into one answer with real usage');

  // HTTP 200 with an in-stream error must not become an empty success.
  mode = 'business-error';
  const failed = await chat();
  const failedBody = await failed.text();
  assert.notEqual(failed.status, 200, failedBody);
  pass('an error event inside HTTP 200 is reported as a failure');

  console.log(`RESULT ${checks} Command Code checks passed`);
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
