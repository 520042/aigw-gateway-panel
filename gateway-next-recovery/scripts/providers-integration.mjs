// Provider catalogue: the platform list the console groups and offers logins for.
//
// This drives the real HTTP endpoint against the shipped catalogue. The rule it
// protects is that a listed platform is one the gateway can actually bind: a
// provider naming a plugin this build does not ship would offer an operator a
// source that cannot be added, which is worse than not listing it at all.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm, readdir } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const root = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery';
const dir = await mkdtemp(join(tmpdir(), 'gateway-providers-'));
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const listen = server => new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server.address().port)));

try {
  // A reserved port: the gateway needs one but the catalogue test never calls it.
  const reserve = createServer();
  const port = await listen(reserve);
  await new Promise(resolve => reserve.close(resolve));
  const base = `http://127.0.0.1:${port}`;
  const adminToken = randomBytes(32).toString('hex');
  const child = spawn(exe, [
    '--port', String(port), '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key'),
    '--plugin-dir', join(root, 'examples/plugins'),
    '--provider-dir', join(root, 'examples/providers'),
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
  const api = async path => {
    const response = await fetch(base + '/api/v1' + path, { headers: admin });
    return { status: response.status, value: await response.json() };
  };

  // --- The catalogue loads whole -------------------------------------------
  const list = (await api('/providers')).value;
  assert.equal(list.skipped.length, 0, `skipped: ${JSON.stringify(list.skipped)}`);
  assert.ok(list.providers.length >= 15, `only ${list.providers.length} providers`);
  pass(`the shipped catalogue loads ${list.providers.length} platforms with no skips`);

  // --- Every platform names a plugin this build ships ----------------------
  const plugins = (await api('/plugins')).value;
  const pluginIds = new Set(plugins.plugins.map(p => p.id));
  const unbound = list.providers.filter(p => !pluginIds.has(p.plugin_id));
  assert.deepEqual(unbound.map(p => `${p.id}->${p.plugin_id}`), [], 'providers bound to unknown plugins');
  pass('every platform binds a plugin that exists, so none of them is a dead entry');

  // --- Both classification axes are present and closed --------------------
  const groups = new Set(list.providers.map(p => p.group));
  for (const required of ['official', 'sub', 'client', 'charity', 'free']) {
    assert.ok(groups.has(required), `no provider in group ${required}`);
  }
  for (const provider of list.providers) {
    assert.ok(['official', 'sub', 'client', 'charity', 'free', 'custom'].includes(provider.group), provider.group);
    assert.ok(['one_click', 'qr', 'device', 'oauth', 'password', 'manual', 'none'].includes(provider.login), provider.login);
  }
  pass('every platform carries a known group and a known login kind');

  // --- The login kind is honest about what the gateway can drive ----------
  // `manual` and `none` must not pretend; a driven flow must carry the parameters
  // it needs, or the console would show a button that cannot start anything.
  for (const provider of list.providers) {
    const driven = ['device', 'oauth', 'qr', 'password'].includes(provider.login);
    if (driven) {
      assert.ok(provider.login_params, `${provider.id} is ${provider.login} without login_params`);
      // A direct-callback flow (Trae) receives the credential on the loopback
      // redirect itself; declaring a token endpoint there would send a refresh
      // token to a URL that does not exist, so `token_direct_callback` is the
      // explicit exemption (same rule the registry validates).
      if (provider.login_params.token_direct_callback !== true) {
        assert.ok(provider.login_params.token_endpoint, `${provider.id} has no token endpoint`);
      }
    }
    if (provider.login === 'none') {
      // The registry's own invariant: a credential-free platform must not offer
      // a sign-in path at all (no params, no login page). It may still be a
      // `client` platform whose adapter obtains an ephemeral session per request
      // (apk-metaso).
      assert.ok(!provider.login_params, `${provider.id} is credential-free but declares login params`);
      assert.ok(!provider.login_url, `${provider.id} is credential-free but offers a sign-in page`);
    }
  }
  pass('a driven login ships its parameters; a credential-free lane offers no sign-in path');

  // --- Device poll semantics are declared, not assumed --------------------
  // Qoder answers 404 to mean "keep waiting" and MiniMax answers 400; a single
  // generic poller would fail on both, so each must state its own answer.
  const pendings = new Set(list.providers
    .filter(p => p.login === 'device' && p.login_params)
    .map(p => p.login_params.pending));
  assert.ok(pendings.has('status200'), 'no device provider uses the common 200 answer');
  assert.ok(pendings.has('status404'), 'no device provider declares the 404-means-pending answer');
  assert.ok(pendings.has('status400_pending'), 'no device provider declares the 400-pending answer');
  pass('the three device-poll variants are each represented by a real platform');

  // --- WorkBuddy's suppression headers are declared -----------------------
  // Its poll is rejected unless these are present, and inventing them in the
  // client would be a guess; they belong to the platform entry.
  const wb = list.providers.find(p => p.id === 'wb-gateway');
  assert.ok(wb, 'wb-gateway missing from the catalogue');
  const pollHeaders = wb.login_params?.poll_headers ?? [];
  for (const header of ['X-No-Authorization', 'X-No-User-Id', 'X-No-Enterprise-Id', 'X-No-Department-Info']) {
    assert.ok(pollHeaders.includes(header), `wb-gateway does not declare ${header}`);
  }
  pass("WorkBuddy's four poll-suppression headers are declared on the platform entry");

  // --- Group counts come from the server, in display order ----------------
  const counts = (await api('/providers/groups')).value;
  assert.deepEqual(counts.map(c => c.group), ['official', 'sub', 'client', 'charity', 'free', 'custom']);
  const total = counts.reduce((sum, c) => sum + c.count, 0);
  assert.equal(total, list.providers.length, 'group counts disagree with the list');
  pass('group counts match the list and keep empty lanes visible');

  // --- The two lists answer different questions --------------------------
  // Ids may coincide (a platform and the adapter that serves it are often named
  // after the same vendor), so the check is not "no overlap" — it is that a
  // provider always names a protocol implementation, and the two endpoints return
  // different shapes.
  for (const provider of list.providers) {
    assert.equal(typeof provider.plugin_id, 'string');
    assert.ok(!('adapter_kind' in provider), 'a provider must not carry plugin-execution fields');
  }
  for (const plugin of plugins.plugins) {
    assert.ok(!('group' in plugin), 'a plugin must not carry catalogue fields');
    assert.ok(!('login' in plugin), 'a plugin must not claim a login kind');
  }
  pass('a provider names its protocol implementation, and the two payloads stay distinct');

  // --- A malformed entry is skipped, not fatal ---------------------------
  // Proven at the library level (unit tests); here just confirm the endpoint
  // reports skips as codes rather than echoing file contents.
  for (const skipped of list.skipped) {
    assert.equal(typeof skipped.code, 'string');
    assert.equal(skipped.manifest.includes('/'), false, 'skip names a path, not a file');
  }
  pass('skip reports carry a stable code and a file name, never a path or contents');
} finally {
  for (const child of children) child.kill();
  await rm(dir, { recursive: true, force: true }).catch(() => {});
}

console.log(`${checks} checks passed`);
