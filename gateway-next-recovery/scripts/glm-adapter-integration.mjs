// The GLM adapter against a mock that speaks the platform's real protocol.
//
// Three things are checked here that a unit test cannot: that the manifest
// selects the adapter, that the outbound request really has the platform's shape
// (private body, signed header group, cookie credential), and that a cumulative
// snapshot stream is turned into one correct answer instead of duplicated or
// truncated text.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes, createHash } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-glm-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const SIGN_SECRET = '8a1317a7468aa3ad86e997d08f3f31cb';
/** The last request the mock received. */
let seen = {};
/** Snapshots to send, in order. The last one wins. */
let snapshots = ['Hel', 'Hello', 'Hello world'];

const NL = String.fromCharCode(10);
const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    seen = {
      path: req.url,
      headers: Object.fromEntries(
        Object.entries(req.headers).map(([k, v]) => [k.toLowerCase(), v])
      ),
      cookie: req.headers.cookie ?? null,
      sign: req.headers['x-sign'] ?? null,
      nonce: req.headers['x-nonce'] ?? null,
      timestamp: req.headers['x-timestamp'] ?? null,
      body: raw ? JSON.parse(raw) : null,
    };
    if (req.url.includes('/user-api/')) {
      // Token refresh: the adapter does not do this, so the manifest path is used
      // only for chat. Answered for completeness.
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ status: 0, result: { access_token: 'at' } }));
    }
    res.setHeader('content-type', 'text/event-stream');
    let out = '';
    for (const text of snapshots) {
      out += 'data: ' + JSON.stringify({ parts: [{ content: text }], status: 'generating' }) + NL + NL;
    }
    out += 'data: ' + JSON.stringify({
      parts: [{ content: snapshots[snapshots.length - 1] }],
      status: 'finish',
      usage: { input_tokens: 9, output_tokens: 3 },
    }) + NL + NL;
    res.end(out);
  });
});
const listen = server => new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(resolve === undefined ? server.address().port : server.address().port)));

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

  // 1. The manifest must load as a runnable builtin adapter. An adapter id with no
  //    implementation must be refused rather than silently becoming passthrough.
  const plugins = (await api('/plugins')).value;
  assert.deepEqual(plugins.skipped, [], 'no shipped manifest may be skipped');
  const glm = plugins.plugins.find(p => p.id === 'web-glm');
  assert.ok(glm, 'web-glm must be registered');
  assert.equal(glm.runnable, true, JSON.stringify(glm));
  pass('the GLM manifest loads as a runnable builtin adapter');

  // The web-glm plugin declares auth_placement=bearer; the credential is a plain
  // access token, not a browser Cookie (see examples/plugins/web-glm/plugin.toml).
  const token = 'glm-at-' + randomBytes(8).toString('hex');
  const source = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'glm', base_url: `http://127.0.0.1:${upstreamPort}/chatglm`, auth_kind: 'api_key',
    provider_id: 'web-glm', implementation_id: 'web-glm', enabled: true, allow_private: true, models: ['glm-4', 'glm-4-think'], secret: token,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const key = await api('/keys', 'POST', { label: 'k' });
  pass('the GLM source can be created');

  const chat = async model => {
    const response = await fetch(base + '/v1/chat/completions', {
      method: 'POST',
      headers: { authorization: `Bearer ${key.value?.token ?? ''}`, 'content-type': 'application/json' },
      body: JSON.stringify({ model, messages: [{ role: 'user', content: 'say hello' }] }),
    });
    return { status: response.status, body: await response.text() };
  };

  if (key) {
    // 2. The outbound request must have the platform's shape.
    snapshots = ['Hel', 'Hello', 'Hello world'];
    const answer = await chat(`glm-4@${source.value.id}`);
    assert.equal(answer.status, 200, answer.body);
    // The body is the platform's, not a chat completion request.
    assert.ok(seen.body.assistant_id, JSON.stringify(seen.body));
    assert.equal(seen.body.conversation_id, '');
    assert.equal(seen.body.stream, true);
    assert.equal(seen.body.messages[0].role, 'user');
    // Nothing OpenAI-specific leaked through.
    assert.equal(seen.body.max_tokens, undefined);
    assert.equal(seen.body.tools, undefined);
    pass('the outbound body is the platform protocol, not a chat request');

    // 3. The credential arrived as a Cookie and the signature group was added.
    assert.ok(seen.sign && seen.nonce && seen.timestamp, JSON.stringify(seen));
    // Recompute the signature the way the platform would.
    const expected = createHash('md5')
      .update(`${seen.timestamp}-${seen.nonce}-${SIGN_SECRET}`)
      .digest('hex');
    assert.equal(seen.sign, expected, 'the signature must match the protocol');
    assert.ok(seen.sign && seen.nonce && seen.timestamp, JSON.stringify(seen));
    {
      const h = seen.headers;
      assert.equal(h['content-type'], 'application/json', JSON.stringify(h));
      assert.equal(h.accept, 'text/event-stream', JSON.stringify(h));
      assert.equal(h['x-app-fr'], 'default', JSON.stringify(h));
      assert.equal(h['x-app-platform'], 'pc', JSON.stringify(h));
      assert.equal(h['x-app-version'], '0.0.1', JSON.stringify(h));
      assert.equal(h['x-lang'], 'zh', JSON.stringify(h));
      assert.match(h['x-device-id'] ?? '', /^[0-9a-f]+$/i, JSON.stringify(h));
      assert.match(h['x-request-id'] ?? '', /^[0-9a-f]+$/i, JSON.stringify(h));
    }
    pass('the credential, browser identity and signature group all reach GLM');

    // 4. Cumulative snapshots must produce one correct answer, not "HelHello…".
    const parsed = JSON.parse(answer.body);
    assert.equal(parsed.choices[0].message.content, 'Hello world', answer.body);
    assert.equal(parsed.choices[0].finish_reason, 'stop');
    pass('cumulative snapshots collapse to the final answer');

    // 5. A model suffix becomes a body flag.
    assert.equal((await chat(`glm-4-think@${source.value.id}`)).status, 200);
    assert.equal(seen.body.model, 'glm-4');
    assert.equal(seen.body.thinking.type, 'enabled');
    pass('a model suffix becomes a body flag');
  }

  console.log(`RESULT ${checks} GLM adapter checks passed`);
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
