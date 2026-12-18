import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, mkdir, readFile, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-plugin-identity-'));
const catalog = join(dir, 'plugins');
await mkdir(catalog);
const template = await readFile(new URL('../crates/gateway-plugin-registry/manifests/openai-compatible.toml', import.meta.url), 'utf8');
const pluginDir = join(catalog, 'identity-demo');
await mkdir(pluginDir);
const manifest = transform => writeFile(
  join(pluginDir, 'plugin.toml'),
  transform(template.replace('id = "openai-compatible"', 'id = "identity-demo"')),
);
const token = randomBytes(32).toString('hex');
const children = new Set();
const upstreamHits = [];
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const mock = createServer(async (req, res) => {
  for await (const _ of req) { /* drain, never inspect credentials */ }
  upstreamHits.push(req.url);
  res.setHeader('content-type', 'application/json');
  if (req.method === 'GET') return res.end(JSON.stringify({ object: 'list', data: [{ id: 'fixture-model' }] }));
  res.end(JSON.stringify({ object: 'chat.completion', choices: [{ index: 0, message: { role: 'assistant', content: 'ok' }, finish_reason: 'stop' }] }));
});
const listen = server => new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server.address().port)));

async function freePort() {
  const probe = createServer();
  const port = await listen(probe);
  await new Promise(resolve => probe.close(resolve));
  return port;
}

async function start() {
  const port = await freePort();
  const child = spawn(exe, ['--port', String(port), '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key'), '--plugin-dir', catalog], {
    env: { ...process.env, GATEWAY_ADMIN_TOKEN: token }, stdio: ['ignore', 'pipe', 'pipe'],
  });
  children.add(child);
  let output = '';
  child.stdout.on('data', bytes => output += bytes);
  child.stderr.on('data', bytes => output += bytes);
  child.on('error', error => output += error.message);
  const base = `http://127.0.0.1:${port}`;
  for (let i = 0; i < 150; i++) {
    if (child.exitCode !== null) throw new Error(output);
    try { if ((await fetch(base + '/healthz')).ok) return { child, base, output: () => output }; } catch { /* wait for local process */ }
    await new Promise(resolve => setTimeout(resolve, 80));
  }
  throw new Error(output);
}

async function stop(server) {
  if (server.child.exitCode === null) {
    const exited = new Promise(resolve => server.child.once('exit', resolve));
    server.child.kill();
    await exited;
  }
  children.delete(server.child);
}

function api(server) {
  return async (path, method = 'GET', body) => {
    const response = await fetch(server.base + '/api/v1' + path, {
      method,
      headers: { 'x-gateway-admin': token, ...(body === undefined ? {} : { 'content-type': 'application/json' }) },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(20000),
    });
    const text = await response.text();
    return { status: response.status, value: text ? JSON.parse(text) : null };
  };
}

try {
  const mockPort = await listen(mock);
  await manifest(text => text);
  let server = await start();
  let call = api(server);
  const payload = {
    implementation_kind: 'first_party', capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'identity connection', provider_id: 'identity-demo', implementation_id: 'identity-demo',
    base_url: `http://127.0.0.1:${mockPort}/v1`, auth_kind: 'none', models: ['fixture-model'],
    enabled: true, allow_private: true,
  };
  const check = id => call(`/provider-connections/${id}/model-check`, 'POST', { model: 'fixture-model' });
  let result = await call('/provider-connections', 'POST', payload);
  assert.equal(result.status, 201, JSON.stringify(result));
  const id = result.value.id;
  result = await check(id);
  assert.equal(result.status, 200, JSON.stringify(result));
  assert.equal(result.value.outcome, 'available', JSON.stringify(result.value));
  assert.equal(upstreamHits.at(-1), '/v1/chat/completions');
  pass('baseline model check becomes available on the manifest path');

  const restart = async () => {
    await stop(server);
    server = await start();
    call = api(server);
  };

  // Cosmetic edit: only display text changes. The next check must still use
  // the same path and keep working.
  await manifest(text => text.replace('"zh-CN" = "OpenAI 兼容"', '"zh-CN" = "改了名字"'));
  await restart();
  result = await check(id);
  assert.equal(result.status, 200, JSON.stringify(result));
  assert.equal(result.value.outcome, 'available', JSON.stringify(result.value));
  assert.equal(upstreamHits.at(-1), '/v1/chat/completions', 'a cosmetic edit must not move the path');
  pass('cosmetic manifest change keeps the execution path');

  // Executable change: chat path moves. A restart must pick the new identity
  // up without any persisted per-connection state getting in the way.
  await manifest(text => text.replace('chat_path = "chat/completions"', 'chat_path = "v2/chat"'));
  await restart();
  result = await check(id);
  assert.equal(result.status, 200, JSON.stringify(result));
  assert.equal(result.value.outcome, 'available', JSON.stringify(result.value));
  assert.equal(upstreamHits.at(-1), '/v1/v2/chat', 'the edited manifest path must be used after restart');
  pass('execution change takes effect after restart without a stale cached identity');

  // A second instance on the same data directory is refused.
  const port = await freePort();
  const second = spawn(exe, ['--port', String(port), '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key'), '--plugin-dir', catalog], {
    env: { ...process.env, GATEWAY_ADMIN_TOKEN: token }, stdio: ['ignore', 'pipe', 'pipe'],
  });
  children.add(second);
  let secondOutput = '';
  second.stdout.on('data', bytes => secondOutput += bytes);
  second.stderr.on('data', bytes => secondOutput += bytes);
  const exited = await new Promise(resolve => {
    const timer = setTimeout(() => resolve(false), 15000);
    second.once('exit', () => { clearTimeout(timer); resolve(true); });
  });
  assert.ok(exited, 'second instance must not keep running');
  assert.match(secondOutput, /already in use/);
  pass('second gateway on the same data directory is refused');

  await stop(server);
  console.log(`RESULT ${checks} plugin identity checks passed`);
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
