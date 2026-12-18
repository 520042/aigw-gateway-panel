// Metaso: home-page meta-token bootstrap, ticket cookies, OpenAI-shaped deltas.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-metaso-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const UID = 'u-' + randomBytes(6).toString('hex');
const SID = randomBytes(6).toString('hex');
const TOKEN = 'mt-' + randomBytes(6).toString('hex');
let seen = { homeCookie: null, homeAccept: null, chatBody: null, chatCookie: null };

const sse = (...frames) => frames.map(f => `data: ${JSON.stringify(f)}\n\n`).join('');
const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    if (req.method === 'GET' && req.url === '/') {
      seen.homeCookie = req.headers.cookie ?? null;
      seen.homeAccept = req.headers.accept ?? null;
      res.setHeader('content-type', 'text/html; charset=utf-8');
      // Attribute order deliberately puts content before id.
      return res.end(`<html><head><meta content="${TOKEN}" id="meta-token"></head><body>ok</body></html>`);
    }
    if (req.method === 'GET' && req.url === '/api/my-info') {
      res.statusCode = 401;
      return res.end('{}');
    }
    if (req.method === 'POST' && req.url === '/api/search/chat') {
      seen.chatBody = raw ? JSON.parse(raw) : null;
      seen.chatCookie = req.headers.cookie ?? null;
      res.setHeader('content-type', 'text/event-stream');
      return res.end(sse(
        { type: 'heartbeat' },
        { choices: [{ delta: { content: 'answer' } }] },
        { choices: [{ delta: { content: ' done' } }] },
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
  assert.deepEqual(plugins.skipped, [], 'the Metaso manifest must load');
  const plugin = plugins.plugins.find(p => p.id === 'metaso');
  assert.ok(plugin && plugin.runnable, JSON.stringify(plugin));
  pass('the Metaso manifest loads as a runnable adapter');

  const source = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'metaso', base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    provider_id: 'metaso', implementation_id: 'metaso', enabled: true, allow_private: true, models: ['metaso:scholar'],
    secret: `${UID}-${SID}`,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const keyResponse = await api('/keys', 'POST', { label: 'k' });
  assert.equal(keyResponse.status, 201);

  const response = await fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${keyResponse.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({
      model: `metaso:scholar@${source.value.id}`,
      messages: [
        { role: 'system', content: 'be brief' },
        { role: 'user', content: 'older' },
        { role: 'user', content: 'latest question' },
      ],
    }),
  });
  const text = await response.text();
  assert.equal(response.status, 200, text);

  assert.equal(seen.homeAccept, 'text/html');
  assert.ok(seen.homeCookie.includes('tid='));
  assert.ok(seen.homeCookie.includes('uid=') && seen.homeCookie.includes('sid='), seen.homeCookie);
  pass('the home page is fetched as HTML and carries ticket plus login cookies');

  assert.equal(seen.chatBody.token, TOKEN);
  assert.equal(seen.chatBody.stream, true);
  assert.equal(seen.chatBody.mode, 'detail');
  assert.equal(seen.chatBody.engineType, 'scholar');
  assert.equal(seen.chatBody.displayContent, 'be brief\n\nlatest question');
  assert.ok(seen.chatCookie.includes('_c_WBKFRo='));
  pass('the bootstrap token and search body reach the chat endpoint');

  const parsed = JSON.parse(text);
  assert.equal(parsed.choices[0].message.content, 'answer done');
  assert.equal(parsed.choices[0].finish_reason, 'stop');
  pass('heartbeats are skipped and content deltas assemble the answer');

  console.log(`RESULT ${checks} Metaso checks passed`);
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
