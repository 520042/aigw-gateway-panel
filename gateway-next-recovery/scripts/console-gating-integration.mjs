// Console gating: which plugins the panel offers, and whether a built-in
// adapter's source can actually be saved.
//
// These two rules were both wrong in a way only the running console revealed:
// the plugin picker filtered on `adapter_kind === "openai_compatible"` (hiding
// all twenty built-in adapters), and the form refused a source whose placement
// is "none" even though the adapter sends the credential itself. This test
// drives the real HTTP endpoints the panel calls, so a regression in either rule
// shows up here rather than only in a manual click-through.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm, readFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const root = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery';
const dir = await mkdtemp(join(tmpdir(), 'gateway-console-gating-'));
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => { res.statusCode = 404; res.end('{}'); });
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
    '--plugin-dir', join(root, 'examples/plugins'),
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

  // --- The catalogue the picker renders -------------------------------------
  const plugins = (await api('/plugins')).value;
  assert.deepEqual(plugins.skipped, []);
  const runnable = plugins.plugins.filter(p => p.chat && p.runnable !== false);
  const builtins = runnable.filter(p => p.adapter_kind === 'builtin');
  assert.ok(builtins.length >= 18, `built-in adapters offered: ${builtins.length}`);
  pass(`the picker can offer every runnable plugin, including ${builtins.length} built-in adapters`);

  // The exact ids the earlier filter hid. If any of these disappears the console
  // silently loses a source class again.
  const required = ['kiro', 'qoder', 'trae', 'deepseek', 'kuku', 'metaso', 'monkeycode', 'opencode', 'autoclaw', 'doubao', 'yuanbao', 'accio', 'coze', 'mimo', 'orcaterm', 'cloudcode', 'devin', 'commandcode'];
  const ids = new Set(runnable.map(p => p.id));
  const missing = required.filter(id => !ids.has(id));
  assert.deepEqual(missing, [], `hidden built-in adapters: ${missing.join(',')}`);
  pass('every built-in adapter that authenticates itself is selectable');

  // --- A built-in adapter source is saveable ---------------------------------
  // These are the profiles whose placement is "none" yet require a secret; the
  // form previously demanded no-auth and then demanded a secret at the same time.
  // Models each profile actually accepts: an empty manifest list means the
  // profile allows any name, a populated one is enforced.
  const modelFor = { trae: 'GLM-5.3', qoder: 'qmodel-preview', kiro: 'claude-sonnet-4.5', deepseek: 'deepseek-chat' };
  for (const id of ['trae', 'qoder', 'kiro', 'deepseek']) {
    // A loopback base needs the private-network opt-in per source.
    const descriptor = plugins.plugins.find(p => p.id === id);
    const authFields = descriptor.auth_schema?.fields ?? [];
    const needsSecret = authFields.some(f => (f.binding ?? (f.id === 'api_key' ? 'secret' : undefined)) === 'secret' && f.required);
    if (!needsSecret) continue;
    const source = await api('/provider-connections', 'POST', {
      implementation_kind: 'first_party',
      capabilities: ['chat', 'stream', 'models', 'tools'],
      display_name: `gating-${id}`,
      base_url: `http://127.0.0.1:${upstreamPort}`,
      auth_kind: 'api_key',
      provider_id: id, implementation_id: id,
      enabled: true,
      allow_private: true,
      models: [modelFor[id]],
      secret: 'runtime-placeholder-' + randomBytes(6).toString('hex'),
    });
    assert.equal(source.status, 201, `${id}: ${JSON.stringify(source.value)}`);
    assert.equal(source.value.implementation_id, id);
  }
  pass('a connection whose adapter owns the credential is accepted with an api-key profile');

  const saved = (await api('/provider-connections')).value;
  assert.ok(saved.filter(s => s.display_name.startsWith('gating-')).length >= 3, 'connections persisted');
  pass('those sources persist and list back');

  // --- The bundle actually shipped --------------------------------------------
  // The console is embedded at compile time; serving a stale bundle silently
  // undoes every frontend fix. Compare what the server returns with the file.
  const indexHtml = await (await fetch(base + '/app/')).text();
  const served = indexHtml.match(/assets\/index-[A-Za-z0-9_-]+\.js/)?.[0];
  const onDisk = (await readFile(join(root, 'web-dist/index.html'), 'utf8')).match(/assets\/index-[A-Za-z0-9_-]+\.js/)?.[0];
  assert.ok(served, 'index.html references a bundle');
  assert.equal(served, onDisk, `server serves ${served} but disk has ${onDisk}; rebuild the binary`);
  pass('the served console bundle matches the built assets');

  console.log(`RESULT ${checks} console gating checks passed`);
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
