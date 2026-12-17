import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, mkdir, readFile, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the newly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-plugin-contract-'));
const token = randomBytes(32).toString('hex');
const children = new Set();
const captured = [];
let checks = 0;
function pass(name) { checks++; console.log(`PASS ${name}`); }
function listen(server) { return new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server.address().port))); }
const mock = createServer(async (req, res) => {
  let body = '';
  for await (const chunk of req) body += chunk;
  captured.push({ path: req.url, headers: req.headers, body: body ? JSON.parse(body) : null });
  res.setHeader('content-type', 'application/json');
  if (req.method === 'GET') res.end(JSON.stringify({ object: 'list', data: [{ id: 'fixture-model' }] }));
  else res.end(JSON.stringify({ object: 'chat.completion', choices: [{ index: 0, message: { role: 'assistant', content: 'local fixture' }, finish_reason: 'stop' }] }));
});
try {
  const mockPort = await listen(mock);
  const reserve = createServer();
  const gatewayPort = await listen(reserve);
  await new Promise(resolve => reserve.close(resolve));
  const base = `http://127.0.0.1:${gatewayPort}`;
  const template = await readFile(new URL('../crates/gateway-plugin-registry/manifests/openai-compatible.toml', import.meta.url), 'utf8');
  async function manifest(id, edit = value => value) {
    const target = join(dir, 'plugins', id);
    await mkdir(target, { recursive: true });
    await writeFile(join(target, 'plugin.toml'), edit(template.replace('id = "openai-compatible"', `id = "${id}"`)));
  }
  await manifest('vendor-fixture', text => text
    .replace('id = "api_key"', 'id = "vendor_key"\nbinding = "secret"')
    .replace('default = "API key"', 'default = "Vendor fixture credential"')
    .replace('required = false\nsensitive = true', 'required = true\nsensitive = true')
    .replace('chat_path = "chat/completions"', 'chat_path = "custom/chat"')
    .replace('models_path = "models"', 'models_path = "custom/models"')
    .replace('auth_placement = "bearer"', 'auth_placement = "header"\nauth_header = "x-fixture-key"'));
  await manifest('runtime-sidecar', text => text.replace('adapter_kind = "openai_compatible"', 'adapter_kind = "sidecar"'));
  await manifest('no-chat', text => text.replace('chat = true', 'chat = false').replace('streaming = true', 'streaming = false').replace('tool_calling = true', 'tool_calling = false'));
  await manifest('no-stream', text => text.replace('streaming = true', 'streaming = false'));
  await manifest('no-tools', text => text.replace('tool_calling = true', 'tool_calling = false'));
  await manifest('schema-unsupported', text => text.replace('id = "base_url"', 'id = "tenant_region"'));
  await manifest('forbidden-host', text => text.replace('auth_placement = "bearer"', 'auth_placement = "header"\nauth_header = "Host"'));
  const child = spawn(exe, ['--port', String(gatewayPort), '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key'), '--plugin-dir', join(dir, 'plugins')], {
    env: { ...process.env, GATEWAY_ADMIN_TOKEN: token }, stdio: ['ignore', 'pipe', 'pipe'],
  });
  children.add(child);
  let diagnostics = '';
  child.stdout.on('data', bytes => diagnostics += bytes);
  child.stderr.on('data', bytes => diagnostics += bytes);
  child.on('error', error => diagnostics += error.message);
  let ready = false;
  for (let i = 0; i < 150; i++) {
    if (child.exitCode !== null) throw Error(diagnostics);
    try { if ((await fetch(base + '/healthz')).ok) { ready = true; break; } } catch { /* Wait only for the local fixture process. */ }
    await new Promise(resolve => setTimeout(resolve, 80));
  }
  assert.ok(ready, diagnostics);
  async function api(path, method = 'GET', body) {
    const r = await fetch(base + '/api/v1' + path, { method, headers: { 'x-gateway-admin': token, ...(body === undefined ? {} : { 'content-type': 'application/json' }) }, body: body === undefined ? undefined : JSON.stringify(body), signal: AbortSignal.timeout(15000) });
    const text = await r.text();
    return { status: r.status, value: text ? JSON.parse(text) : null };
  }
  const catalog = await api('/plugins');
  assert.equal(catalog.status, 200);
  const vendor = catalog.value.plugins.find(p => p.id === 'vendor-fixture');
  assert.equal(vendor.runnable, true);
  assert.equal(vendor.auth_schema.fields[0].binding, 'secret');
  assert.equal(vendor.protocol_profile.auth_header, 'x-fixture-key');
  assert.ok(!JSON.stringify(catalog.value).includes(dir));
  pass('schema and profile metadata are exposed without host paths');
  assert.equal(catalog.value.plugins.find(p => p.id === 'runtime-sidecar').runnable, false);
  assert.equal(catalog.value.plugins.find(p => p.id === 'schema-unsupported').runnable, false);
  assert.ok(catalog.value.skipped.length >= 1);
  pass('unsupported runtime/schema are visible and reserved-header manifest is skipped');
  const payload = { name: 'plugin integration', base_url: `http://127.0.0.1:${mockPort}/v1`, auth_kind: 'bearer', plugin_id: 'vendor-fixture', models: ['fixture-model'], enabled: true, allow_private: true, secret: 'fixture-secret-only' };
  for (const plugin_id of ['runtime-sidecar', 'no-chat', 'schema-unsupported']) {
    const before = captured.length;
    const bad = await api('/sources', 'POST', { ...payload, plugin_id });
    assert.ok(bad.status >= 400, JSON.stringify(bad));
    assert.equal(captured.length, before);
  }
  pass('unsupported runtime, chat and schema bindings fail before upstream I/O');
  let result = await api('/sources', 'POST', { ...payload, secret: undefined });
  assert.ok(result.status >= 400);
  pass('schema-required credential cannot be omitted on creation');
  result = await api('/sources', 'POST', payload);
  assert.equal(result.status, 201, JSON.stringify(result));
  const source = result.value;
  assert.equal(source.has_secret, true);
  assert.ok(!JSON.stringify(source).includes(payload.secret));
  pass('schema-driven source creation stores a write-only credential');
  const chat = { model: `fixture-model@${source.id}`, messages: [{ role: 'user', content: 'local only' }], stream: false };
  result = await api('/chat/completions', 'POST', chat);
  assert.equal(result.status, 200, JSON.stringify(result));
  assert.equal(captured.at(-1).path, '/v1/custom/chat');
  assert.equal(captured.at(-1).headers['x-fixture-key'], payload.secret);
  assert.equal(captured.at(-1).headers.authorization, undefined);
  pass('custom path and credential placement work through actual gateway routing');
  result = await api(`/sources/${source.id}/sync`, 'POST', {});
  assert.equal(result.status, 200, JSON.stringify(result));
  assert.equal(captured.at(-1).path, '/v1/custom/models');
  pass('model synchronization uses the same plugin profile');
  result = await api(`/sources/${source.id}/test`, 'POST', { model: 'fixture-model' });
  assert.equal(result.status, 200, JSON.stringify(result));
  assert.equal(result.value.status, 'available');
  assert.equal(captured.at(-1).path, '/v1/custom/chat');
  pass('manual model verification uses the same plugin profile');
  result = await api(`/sources/${source.id}`, 'PUT', { ...payload, name: 'renamed', secret: undefined });
  assert.equal(result.status, 200, JSON.stringify(result));
  assert.equal(result.value.has_secret, true);
  pass('omitted secret preserves an existing credential for the same plugin');
  result = await api(`/sources/${source.id}`, 'PUT', { ...payload, plugin_id: 'openai-compatible', secret: undefined });
  assert.ok(result.status >= 400);
  pass('changing plugin does not silently reuse the previous credential');
  for (const plugin_id of ['no-stream', 'no-tools']) {
    result = await api('/sources', 'POST', { ...payload, plugin_id });
    assert.equal(result.status, 201, JSON.stringify(result));
    const before = captured.length;
    const body = { ...chat, model: `fixture-model@${result.value.id}` };
    if (plugin_id === 'no-stream') body.stream = true;
    else body.tools = [{ type: 'function', function: { name: 'lookup', parameters: { type: 'object' } } }];
    const rejected = await api('/chat/completions', 'POST', body);
    assert.ok(rejected.status >= 400, JSON.stringify(rejected));
    assert.equal(captured.length, before);
    pass(`${plugin_id} capability is enforced before upstream I/O`);
  }
  const records = await api('/requests');
  assert.ok(!JSON.stringify(records.value).includes(payload.secret));
  pass('request journal excludes plugin credentials');
  console.log(`RESULT ${checks} plugin integration checks passed`);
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
