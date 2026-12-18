// CloudCode/Antigravity: project probe -> GCP project in envelope -> Gemini SSE.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-cloudcode-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const TOKEN = 'ya29.' + randomBytes(6).toString('hex');
const PROJECT = 'proj-' + randomBytes(4).toString('hex');
let seen = { loads: 0, onboards: 0, chat: null, auth: null, ua: null };
let mode = 'direct';
const ONBOARD_PROJECT = 'onboard-' + randomBytes(4).toString('hex');

const sse = (...frames) => frames.map(f => `data: ${JSON.stringify(f)}\n\n`).join('');
const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    res.setHeader('content-type', 'application/json');
    if (req.url === '/v1internal:loadCodeAssist') {
      seen.loads++;
      seen.auth = req.headers.authorization ?? null;
      seen.ua = req.headers['user-agent'] ?? null;
      if (mode === 'onboard') {
        return res.end(JSON.stringify({ allowedTiers: [{ id: 'free-tier', isDefault: true }] }));
      }
      return res.end(JSON.stringify({ cloudaicompanionProject: PROJECT }));
    }
    if (req.url === '/v1internal:onboardUser') {
      seen.onboards++;
      if (mode === 'onboard' && seen.onboards >= 2) {
        return res.end(JSON.stringify({ cloudaicompanionProject: ONBOARD_PROJECT }));
      }
      return res.end(JSON.stringify({ done: false }));
    }
    if (req.url.startsWith('/v1internal:streamGenerateContent')) {
      seen.chat = raw ? JSON.parse(raw) : null;
      res.setHeader('content-type', 'text/event-stream');
      return res.end(sse(
        { response: { candidates: [{ content: { parts: [{ text: 'THINK', thought: true }] } }] } },
        { response: { candidates: [{ content: { parts: [{ text: 'Hello' }] } }] } },
        { response: { candidates: [{ content: { parts: [{ text: ' world' }] }, finishReason: 'STOP' }], usageMetadata: { promptTokenCount: 5, candidatesTokenCount: 2 } } },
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
  assert.deepEqual(plugins.skipped, [], 'the CloudCode manifest must load');
  const plugin = plugins.plugins.find(p => p.id === 'cloudcode');
  assert.ok(plugin && plugin.runnable, JSON.stringify(plugin));
  pass('the CloudCode manifest loads as a runnable adapter');

  // Compound credential: token is read from access_token by the adapter/probe.
  const credential = JSON.stringify({ access_token: TOKEN });
  const source = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'cloudcode', base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    provider_id: 'cloudcode', implementation_id: 'cloudcode', enabled: true, allow_private: true, models: ['gemini-3-flash'], secret: credential,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const key = await api('/keys', 'POST', { label: 'k' });
  assert.equal(key.status, 201);
  const chat = () => fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({
      model: `gemini-3-flash@${source.value.id}`,
      messages: [{ role: 'system', content: 'be brief' }, { role: 'user', content: 'hi' }],
    }),
  });

  const response = await chat();
  const text = await response.text();
  assert.equal(response.status, 200, text);
  assert.equal(seen.loads, 1, JSON.stringify(seen));
  assert.equal(seen.onboards, 0, 'a direct project answer must skip onboarding');
  assert.equal(seen.auth, `Bearer ${TOKEN}`);
  assert.ok(seen.ua.includes('antigravity'));
  pass('the probe uses the compound token and official-client headers');

  assert.equal(seen.chat.project, PROJECT);
  assert.equal(seen.chat.userAgent, 'antigravity');
  assert.ok(seen.chat.request.contents.length === 1);
  assert.equal(seen.chat.request.systemInstruction.parts[0].text, 'be brief');
  assert.ok(seen.chat.requestId.startsWith('agent-'));
  pass('the discovered project and Gemini envelope reach the generation endpoint');

  const parsed = JSON.parse(text);
  assert.equal(parsed.choices[0].message.content, 'Hello world');
  assert.ok(!JSON.stringify(parsed).includes('THINK'), 'thought frames must not be answers');
  assert.equal(parsed.usage.prompt_tokens, 5);
  pass('thought frames are excluded and usage is preserved');

  // A credential that already carries project_id must skip the control plane.
  const ownProject = 'embedded-' + randomBytes(4).toString('hex');
  const embedded = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'cloudcode-embedded', base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    provider_id: 'cloudcode', implementation_id: 'cloudcode', enabled: true, allow_private: true, models: ['gemini-3-flash'],
    secret: JSON.stringify({ access_token: TOKEN, project_id: ownProject }),
  });
  assert.equal(embedded.status, 201, JSON.stringify(embedded.value));
  seen.loads = 0;
  seen.chat = null;
  const embeddedResponse = await fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({ model: `gemini-3-flash@${embedded.value.id}`, messages: [{ role: 'user', content: 'hi' }] }),
  });
  const embeddedText = await embeddedResponse.text();
  assert.equal(embeddedResponse.status, 200, embeddedText);
  assert.equal(seen.loads, 0, 'an embedded project must not call loadCodeAssist');
  assert.equal(seen.chat.project, ownProject);
  pass('a credential with project_id skips project discovery');

  // First use may require onboarding; the host polls it to a real project.
  mode = 'onboard';
  seen.loads = 0;
  seen.onboards = 0;
  seen.chat = null;
  const onboardResponse = await chat();
  const onboardText = await onboardResponse.text();
  assert.equal(onboardResponse.status, 200, onboardText);
  assert.equal(seen.loads, 1);
  assert.ok(seen.onboards >= 2, JSON.stringify(seen));
  assert.equal(seen.chat.project, ONBOARD_PROJECT);
  pass('onboarding is polled until the project is provisioned');

  console.log(`RESULT ${checks} CloudCode checks passed`);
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
