// Codex and Cline: plain OpenAI passthrough. Cline additionally proves that
// verification is a real chat probe, not a /models read (that endpoint is public
// upstream and would accept a wrong key).
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-codex-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const CODEX_KEY = 'sk-' + randomBytes(8).toString('hex');
const CLINE_TOKEN = 'cl-' + randomBytes(8).toString('hex');
let seen = { codex: null, clineChat: 0, clineModels: 0, clineAuth: null };

const sse = (...frames) => frames.map(f => `data: ${JSON.stringify(f)}\n\n`).join('') + 'data: [DONE]\n\n';
const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    if (req.url === '/v1/chat/completions') {
      seen.codex = { headers: req.headers, body: raw ? JSON.parse(raw) : null };
      res.setHeader('content-type', 'text/event-stream');
      return res.end(sse(
        { choices: [{ delta: { content: 'codex' } }] },
        { choices: [{ delta: {}, finish_reason: 'stop' }] },
      ));
    }
    if (req.url === '/api/v1/chat/completions') {
      seen.clineChat++;
      seen.clineAuth = req.headers.authorization ?? null;
      const wantsStream = (raw ? JSON.parse(raw) : {}).stream === true;
      if (!wantsStream) {
        res.setHeader('content-type', 'application/json');
        return res.end(JSON.stringify({ id: 'c1', object: 'chat.completion', created: 1, model: 'claude-sonnet-4-5',
          choices: [{ index: 0, finish_reason: 'stop', message: { role: 'assistant', content: 'cline' } }] }));
      }
      res.setHeader('content-type', 'text/event-stream');
      return res.end(sse(
        { choices: [{ delta: { content: 'cline' } }] },
        { choices: [{ delta: {}, finish_reason: 'stop' }] },
      ));
    }
    if (req.url === '/api/v1/models') {
      // Public upstream: answers 200 even for a wrong key. Counting the calls
      // proves verification does not trust this endpoint.
      seen.clineModels++;
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ data: [{ id: 'claude-sonnet-4-5' }] }));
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
  assert.deepEqual(plugins.skipped, []);
  for (const id of ['codex', 'cline']) {
    const plugin = plugins.plugins.find(p => p.id === id);
    assert.ok(plugin && plugin.runnable, `${id}: ${JSON.stringify(plugin)}`);
  }
  pass('the Codex and Cline manifests load as runnable adapters');

  const key = await api('/keys', 'POST', { label: 'k' });
  assert.equal(key.status, 201);
  const chat = (model, sourceId) => fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({ model: `${model}@${sourceId}`, stream: true, messages: [{ role: 'user', content: 'hi' }] }),
  });

  const codexSource = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party', capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'codex', provider_id: 'codex', implementation_id: 'codex',
    base_url: `http://127.0.0.1:${upstreamPort}/v1`, auth_kind: 'api_key', enabled: true, allow_private: true,
    models: ['gpt-5.1'], secret: CODEX_KEY,
  });
  assert.equal(codexSource.status, 201, JSON.stringify(codexSource.value));
  const codexResponse = await chat('gpt-5.1', codexSource.value.id);
  const codexText = await codexResponse.text();
  assert.equal(codexResponse.status, 200, codexText);
  assert.equal(seen.codex.headers.authorization, `Bearer ${CODEX_KEY}`);
  assert.equal(seen.codex.body.model, 'gpt-5.1');
  assert.ok(codexText.includes('"content":"codex"'), codexText);
  pass('Codex passes the request through to the /v1 origin with a bearer token');

  const clineSource = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party', capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'cline', provider_id: 'cline', implementation_id: 'cline',
    base_url: `http://127.0.0.1:${upstreamPort}/api/v1`, auth_kind: 'api_key', enabled: true, allow_private: true,
    models: ['claude-sonnet-4-5'], secret: CLINE_TOKEN,
  });
  assert.equal(clineSource.status, 201, JSON.stringify(clineSource.value));
  const clineResponse = await chat('claude-sonnet-4-5', clineSource.value.id);
  const clineText = await clineResponse.text();
  assert.equal(clineResponse.status, 200, clineText);
  assert.equal(seen.clineAuth, `Bearer ${CLINE_TOKEN}`);
  assert.ok(!seen.clineAuth.includes('workos:'), 'the stored token is already the Cline token');
  assert.ok(clineText.includes('"content":"cline"'), clineText);
  pass('Cline relays its registered token as a plain bearer without a workos prefix');

  // model-check must be a chat probe: the public /models endpoint proves nothing.
  const before = seen.clineChat;
  const verified = await api(`/provider-connections/${clineSource.value.id}/model-check`, 'POST', { model: 'claude-sonnet-4-5' });
  assert.equal(verified.status, 200, JSON.stringify(verified.value));
  assert.equal(verified.value.outcome, 'available', JSON.stringify(verified.value));
  assert.ok(seen.clineChat > before, `model-check must send a chat request (chat calls: ${seen.clineChat})`);
  assert.equal(seen.clineModels, 0, 'the public /models endpoint must not be used as proof');
  pass('model-check probes with a real chat call and never trusts /models');

  console.log(`RESULT ${checks} Codex/Cline checks passed`);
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
