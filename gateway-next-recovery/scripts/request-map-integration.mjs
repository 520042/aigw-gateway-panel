import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, mkdir, readFile, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-request-map-'));
const catalog = join(dir, 'plugins');
await mkdir(catalog);
const template = await readFile(new URL('../crates/gateway-plugin-registry/manifests/openai-compatible.toml', import.meta.url), 'utf8');
const folder = join(catalog, 'mapped-vendor');
await mkdir(folder);
// Rename the canonical slots the upstream expects, and add a fixed constant.
await writeFile(join(folder, 'plugin.toml'), `${template
  .replace('id = "openai-compatible"', 'id = "mapped-vendor"')
  .replace('chat_path = "chat/completions"', 'chat_path = "generate"')}

[protocol_profile.request_fields]
model = "model_id"
messages = "conversation"
max_tokens = "max_output_tokens"

[protocol_profile.request_fields.fixed]
schema_version = "2"
`);

const token = randomBytes(32).toString('hex');
const children = new Set();
const captured = [];
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const mock = createServer(async (req, res) => {
  let raw = '';
  for await (const chunk of req) raw += chunk;
  const body = raw ? JSON.parse(raw) : null;
  captured.push({ path: req.url, body });
  res.setHeader('content-type', 'application/json');
  if (req.method === 'GET') return res.end(JSON.stringify({ object: 'list', data: [{ id: 'fixture-model' }] }));
  res.end(JSON.stringify({
    object: 'chat.completion',
    choices: [{ index: 0, message: { role: 'assistant', content: 'mapped ok' }, finish_reason: 'stop' }],
  }));
});
const listen = server => new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server.address().port)));
async function freePort() {
  const probe = createServer();
  const port = await listen(probe);
  await new Promise(resolve => probe.close(resolve));
  return port;
}

try {
  const mockPort = await listen(mock);
  const port = await freePort();
  const base = `http://127.0.0.1:${port}`;
  const child = spawn(exe, ['--port', String(port), '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key'), '--plugin-dir', catalog], {
    env: { ...process.env, GATEWAY_ADMIN_TOKEN: token }, stdio: ['ignore', 'pipe', 'pipe'],
  });
  children.add(child);
  let output = '';
  child.stdout.on('data', bytes => output += bytes);
  child.stderr.on('data', bytes => output += bytes);
  for (let i = 0; i < 150; i++) {
    if (child.exitCode !== null) throw new Error(output);
    try { if ((await fetch(base + '/healthz')).ok) break; } catch { /* wait */ }
    await new Promise(resolve => setTimeout(resolve, 80));
  }

  async function api(path, method = 'GET', body) {
    const response = await fetch(base + '/api/v1' + path, {
      method,
      headers: { 'x-gateway-admin': token, ...(body === undefined ? {} : { 'content-type': 'application/json' }) },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(20000),
    });
    const text = await response.text();
    return { status: response.status, value: text ? JSON.parse(text) : null };
  }

  let result = await api('/provider-connections', 'POST', {
    provider_id: 'mapped-vendor-local', display_name: 'mapped vendor',
    implementation_kind: 'first_party', implementation_id: 'mapped-vendor',
    base_url: `http://127.0.0.1:${mockPort}/v1`, auth_kind: 'none',
    capabilities: ['chat', 'stream', 'models'],
    models: ['fixture-model'], enabled: true, allow_private: true,
  });
  assert.equal(result.status, 201, JSON.stringify(result));
  const id = result.value.id;
  pass('connection binds to a plugin with a request field map');

  result = await api('/chat/completions', 'POST', {
    model: `fixture-model@${id}`,
    messages: [{ role: 'user', content: 'hello mapping' }],
    stream: false,
  });
  assert.equal(result.status, 200, JSON.stringify(result));
  const sent = captured.at(-1);
  assert.equal(sent.path, '/v1/generate');
  assert.equal(sent.body.model_id, 'fixture-model');
  assert.equal(sent.body.model, undefined);
  assert.ok(Array.isArray(sent.body.conversation));
  assert.equal(sent.body.messages, undefined);
  assert.equal(sent.body.schema_version, '2');
  assert.equal(sent.body.stream, false);
  pass('renamed slots and fixed values reach the upstream body');

  result = await api(`/provider-connections/${id}/sync`, 'POST', {});
  assert.equal(result.status, 200, JSON.stringify(result));
  assert.equal(captured.at(-1).path, '/v1/generate'.replace('generate', 'models'));
  pass('model sync keeps using its own path');

  // A broken map is rejected at load time, so it can never be bound or executed.
  // Stop the running instance first: one gateway owns a data directory.
  await new Promise(resolve => {
    const exited = new Promise(done => child.once('exit', done));
    child.kill();
    exited.then(resolve);
  });
  children.delete(child);
  const broken = join(catalog, 'broken-map');
  await mkdir(broken);
  await writeFile(join(broken, 'plugin.toml'), template
    .replace('id = "openai-compatible"', 'id = "broken-map"')
    .concat('\n[protocol_profile.request_fields]\nmodel = "nested.path"\n'));
  await new Promise(resolve => {
    const restart = spawn(exe, ['--port', String(port), '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key'), '--plugin-dir', catalog], {
      env: { ...process.env, GATEWAY_ADMIN_TOKEN: token }, stdio: ['ignore', 'pipe', 'pipe'],
    });
    children.add(restart);
    restart.stderr.on('data', bytes => output += bytes);
    setTimeout(() => { restart.kill(); resolve(); }, 1500);
  });
  assert.match(output, /plugin_manifest_skipped .*broken-map.*manifest_invalid_descriptor/);
  pass('a nested-path map is skipped instead of being executed');

  console.log(`RESULT ${checks} request field map checks passed`);
} finally {
  for (const child of children) {
    if (child.exitCode === null) {
      const exited = new Promise(resolve => child.once('exit', resolve));
      child.kill();
      await exited;
    }
  }
  await new Promise(resolve => mock.close(resolve));
  await rm(dir, { recursive: true, force: true });
}
