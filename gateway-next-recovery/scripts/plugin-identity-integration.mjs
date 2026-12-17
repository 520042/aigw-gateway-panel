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
    name: 'identity source', base_url: `http://127.0.0.1:${mockPort}/v1`, auth_kind: 'none',
    plugin_id: 'identity-demo', models: ['fixture-model'], enabled: true, allow_private: true,
  };
  let result = await call('/sources', 'POST', payload);
  assert.equal(result.status, 201, JSON.stringify(result));
  const id = result.value.id;
  result = await call(`/sources/${id}/test`, 'POST', { model: 'fixture-model' });
  assert.equal(result.value.status, 'available');
  pass('baseline model check becomes available');

  let status;
  const restartAndReadStatus = async () => {
    await stop(server);
    server = await start();
    call = api(server);
    status = (await call(`/sources/${id}/verification`)).value.checks.find(c => c.model === 'fixture-model').status;
  };
  // Cosmetic edit: only display text changes.
  await manifest(text => text.replace('"zh-CN" = "OpenAI 兼容"', '"zh-CN" = "改了名字"'));
  const hitsBeforeCosmetic = upstreamHits.length;
  await restartAndReadStatus();
  assert.equal(status, 'available', 'cosmetic edit must not invalidate');
  assert.equal(upstreamHits.length, hitsBeforeCosmetic, 'restart must not probe upstream');
  pass('cosmetic manifest change keeps results and never probes');

  // Executable change: chat path moves.
  await manifest(text => text.replace('chat_path = "chat/completions"', 'chat_path = "v2/chat"'));
  const hitsBeforeChange = upstreamHits.length;
  await restartAndReadStatus();
  assert.equal(status, 'stale', 'execution change must invalidate');
  assert.equal(upstreamHits.length, hitsBeforeChange, 'invalidation must not probe upstream');
  pass('execution change invalidates without an implicit probe');

  // Same manifest again: idempotent, nothing changes.
  await restartAndReadStatus();
  assert.equal(status, 'stale');
  pass('repeated restart with the same manifest is idempotent');

  result = await call(`/sources/${id}/test`, 'POST', { model: 'fixture-model' });
  assert.equal(result.value.status, 'available');
  pass('manual re-test restores availability under the new identity');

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
