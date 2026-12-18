// OrcaTerm: preparation request creates a conversation, then the chat request uses its id.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-orcaterm-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const NL = String.fromCharCode(10);
const TOKEN = 'orca-tok-' + randomBytes(6).toString('hex');
const CONV = 'conv-' + randomBytes(8).toString('hex');
let seen = [];
let mode = 'ok';

const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    seen.push({ path: req.url, auth: req.headers.authorization ?? null, body: raw ? JSON.parse(raw) : null });
    if (req.url.includes('/assistant/conversation')) {
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ code: 0, data: { conversationId: CONV } }));
    }
    res.setHeader('content-type', 'text/event-stream');
    if (mode === 'text-error') {
      return res.end('data: [ERROR]: [LLM_ERROR]: busy' + NL + NL);
    }
    let out = '';
    out += 'data: ' + JSON.stringify({ reasoning: true, reasoningContent: 'thinking…' }) + NL + NL;
    out += 'data: ' + JSON.stringify({ content: 'Hel' }) + NL + NL;
    out += 'data: ' + JSON.stringify({ content: 'lo' }) + NL + NL;
    out += 'data: [DONE]' + NL + NL;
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
  assert.deepEqual(plugins.skipped, [], 'the OrcaTerm manifest must load');
  const plugin = plugins.plugins.find(p => p.id === 'orcaterm');
  assert.ok(plugin && plugin.runnable, JSON.stringify(plugin));
  pass('the OrcaTerm manifest loads as a runnable adapter');

  const source = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'orcaterm', base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    provider_id: 'orcaterm', implementation_id: 'orcaterm', enabled: true, allow_private: true, models: ['orcaterm-model'], secret: TOKEN,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const key = await api('/keys', 'POST', { label: 'k' });
  assert.equal(key.status, 201);
  const chat = () => fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({
      model: `orcaterm-model@${source.value.id}`,
      messages: [{ role: 'user', content: 'hello' }],
    }),
  });

  const response = await chat();
  const body = await response.text();
  assert.equal(response.status, 200, body);
  assert.equal(seen.length, 2, 'a preparation request and one chat request');
  assert.ok(seen[0].path.includes('/assistant/conversation'), seen[0].path);
  assert.ok(seen[1].path.includes('/assistant/chat'), seen[1].path);
  // The id from step one reached the body of step two.
  assert.equal(seen[1].body.conversationId, CONV, JSON.stringify(seen[1].body));
  assert.equal(seen[1].body.input.input, 'user: hello');
  pass('the prepared conversation id reaches the chat request');

  const parsed = JSON.parse(body);
  assert.equal(parsed.choices[0].message.content, 'Hello', body);
  pass('reasoning is excluded and the stream assembles correctly');

  // A plain-text error frame must not become a successful empty answer.
  mode = 'text-error';
  seen = [];
  const failed = await chat();
  const failedBody = await failed.text();
  assert.notEqual(failed.status, 200, failedBody);
  pass('a plain-text error frame is reported as a failure');

  console.log(`RESULT ${checks} OrcaTerm checks passed`);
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
