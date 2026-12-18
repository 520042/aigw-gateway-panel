// Accio adapter: credential in the body, Gemini-shaped request, incremental stream.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-accio-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const NL = String.fromCharCode(10);
const TOKEN = 'accio-tok-' + randomBytes(6).toString('hex');
let seen = {};

const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    seen = { path: req.url, headers: Object.fromEntries(
      Object.entries(req.headers).map(([k, v]) => [k.toLowerCase(), v])
    ), body: raw ? JSON.parse(raw) : null };
    res.setHeader('content-type', 'text/event-stream');
    // Three incremental pieces. Each frame also carries a reasoning part, which
    // must not be mixed into the answer.
    let out = '';
    for (const [index, piece] of ['Hel', 'lo', ' world'].entries()) {
      const payload = {
        content: { parts: [{ text: piece }, { thought: true, text: 'reasoning' }] },
      };
      if (index < 2) payload.partial = true;
      out += 'data: ' + JSON.stringify(payload) + NL + NL;
    }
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
  if (plugins.skipped.length) console.log('SKIPPED:', JSON.stringify(plugins.skipped)); assert.deepEqual(plugins.skipped, [], 'the Accio manifest must load');
  const accio = plugins.plugins.find(plugin => plugin.id === 'accio');
  console.log('ACCIO PLUGIN:', JSON.stringify(accio)); assert.ok(accio && accio.runnable, 'Accio must be a runnable builtin adapter');
  pass('the Accio manifest loads as a runnable adapter');

  const source = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'accio', base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    provider_id: 'accio', implementation_id: 'accio', enabled: true, allow_private: true, models: ['accio-1'], secret: TOKEN,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const key = await api('/keys', 'POST', { label: 'k' });
  assert.equal(key.status, 201);
  const chat = await fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({
      model: `accio-1@${source.value.id}`,
      messages: [
        { role: 'system', content: 'be terse' },
        { role: 'user', content: 'say hello' },
      ],
    }),
  });
  const body = await chat.text();
  assert.equal(chat.status, 200, body);

  // The credential is in the body, not a header.
  assert.equal(seen.body.token, TOKEN, JSON.stringify(seen.body));
  assert.equal(seen.headers.authorization, undefined, 'the gateway must not also send a bearer header');  // Full header gate — see HEADER-ASSERTION-AUDIT-2026-11-24.md.
  {
    const h = seen.headers;
    assert.equal(h['content-type'], 'application/json', JSON.stringify(h));
    assert.equal(h.accept, 'text/event-stream', JSON.stringify(h));
    assert.equal(h['x-app-version'], '0.32.6', JSON.stringify(h));
    assert.ok(['CN', 'GLOBAL'].includes(h['x-package-region']), JSON.stringify(h));
    assert.equal(h.version, '0.32.6', JSON.stringify(h));
  }

  // The body is Gemini-shaped, and a system message traveled as a user turn.
  assert.ok(seen.body.contents && Array.isArray(seen.body.contents));
  assert.equal(seen.body.contents[0].role, 'user');
  assert.equal(seen.body.contents[0].parts[0].text, 'be terse');
  assert.equal(seen.body.messages, undefined, 'an OpenAI messages array must not leak');
  pass('the credential is inside the ADK-shaped body');

  // Incremental pieces were appended, and the reasoning part was excluded.
  const parsed = JSON.parse(body);
  assert.equal(parsed.choices[0].message.content, 'Hello world', body);
  assert.equal(parsed.choices[0].finish_reason, 'stop');
  pass('incremental pieces assemble correctly and reasoning is excluded');

  console.log(`RESULT ${checks} Accio checks passed`);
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
