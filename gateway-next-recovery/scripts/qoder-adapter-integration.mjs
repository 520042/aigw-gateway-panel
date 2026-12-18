// Qoder: identity hop, COSY header group, custom-Base64 body, envelope SSE.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-qoder-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const TOKEN = 'dt-' + randomBytes(8).toString('hex');
const UID = randomBytes(6).toString('hex');
let seen = { userinfoAuth: null, chatHeaders: null, body: null, path: null };

// The inverse of Qoder's custom Base64, so the test can inspect the real body.
const CUSTOM = '_doRTgHZBKcGVjlvpC,@aFSx#DPuNJme&i*MzLOEn)sUrthbf%Y^w.(kIQyXqWA!';
const STD = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
function qoderDecode(encoded) {
  let std = '';
  for (const c of encoded) {
    const i = CUSTOM.indexOf(c);
    if (i >= 0) std += STD[i];
    else if (c === '$') std += '=';
    else std += c;
  }
  const n = std.length;
  const a = Math.floor(n / 3);
  const original = std.slice(n - a) + std.slice(a, n - a) + std.slice(0, a);
  return Buffer.from(original, 'base64');
}

const envelope = body => `data: ${JSON.stringify({ headers: {}, body: JSON.stringify(body), statusCodeValue: 200 })}\n\n`;
const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    if (req.url === '/api/v1/userinfo') {
      seen.userinfoAuth = req.headers.authorization ?? null;
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ uid: UID }));
    }
    if (req.url.startsWith('/algo/api/v2/service/pro/sse/agent_chat_generation')) {
      seen.chatHeaders = req.headers;
      seen.path = req.url;
      seen.body = qoderDecode(raw).toString('utf8');
      res.setHeader('content-type', 'text/event-stream');
      return res.end(
        envelope({ choices: [{ delta: { content: 'signed' } }] }) +
        envelope({ choices: [{ delta: { content: '-ok' } }] }) +
        `data: ${JSON.stringify({ body: '[DONE]', statusCodeValue: 200 })}\n\n`,
      );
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
  assert.deepEqual(plugins.skipped, [], 'the Qoder manifest must load');
  const plugin = plugins.plugins.find(p => p.id === 'qoder');
  assert.ok(plugin && plugin.runnable, JSON.stringify(plugin));
  pass('the Qoder manifest loads as a runnable adapter');

  const source = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'qoder', base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    provider_id: 'qoder', implementation_id: 'qoder', enabled: true, allow_private: true, models: ['qmodel-preview'], secret: TOKEN,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const key = await api('/keys', 'POST', { label: 'k' });
  assert.equal(key.status, 201);

  const response = await fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({
      model: `qmodel-preview@${source.value.id}`,
      messages: [{ role: 'system', content: 'be brief' }, { role: 'user', content: 'hello' }],
    }),
  });
  const text = await response.text();
  assert.equal(response.status, 200, text);

  assert.equal(seen.userinfoAuth, `Bearer ${TOKEN}`);
  pass('the identity hop carries the bearer token and yields the uid');

  const header = name => seen.chatHeaders[name];
  assert.ok(header('authorization').startsWith('Bearer COSY.'), header('authorization'));
  assert.equal(header('cosy-clienttype'), '5');
  assert.equal(header('cosy-user'), UID);
  assert.ok(header('cosy-key') && header('cosy-key').length > 0);
  assert.equal(header('cosy-machineid').length, 32);
  assert.equal(header('cosy-machinetoken').length, 43);
  assert.equal(header('x-model-key'), 'qmodel-preview');
  pass('the COSY header group is complete and bound to the account');

  // The signature segment is a 32-hex MD5 over the five-part input.
  const segments = header('authorization').split('.');
  assert.equal(segments.length, 3);
  assert.match(segments[2], /^[0-9a-f]{32}$/);
  const payload = JSON.parse(Buffer.from(segments[1], 'base64').toString('utf8'));
  assert.ok(payload.cosyVersion);
  assert.equal(payload.version, 'v1');
  assert.ok(payload.info && payload.info.length > 0, 'identity blob must be present');
  pass('the bearer carries a signed payload with the encrypted identity blob');

  // The body must decode with the custom alphabet into the official template.
  const body = JSON.parse(seen.body);
  assert.ok(seen.path.includes('agent_chat_generation'), seen.path);
  assert.equal(body.model_config.key, 'qmodel-preview');
  assert.equal(body.model_config.format, 'openai');
  assert.equal(body.chat_context.text.text, 'hello');
  const messages = body.messages;
  assert.equal(messages[0].role, 'system');
  assert.equal(messages[0].content, 'be brief');
  assert.equal(messages[messages.length - 1].content, 'hello');
  pass('the request body is the official template encoded with the custom alphabet');

  const parsed = JSON.parse(text);
  assert.equal(parsed.choices[0].message.content, 'signed-ok');
  pass('envelope frames are unwrapped into one answer');

  console.log(`RESULT ${checks} Qoder checks passed`);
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
