// The example plugin directory is the documented onboarding path for a new
// source, so a manifest that silently stops loading is a real regression: the
// operator would see an empty model list and a 503 with no explanation.
//
// This suite loads the shipped examples through a real gatewayd binary and
// asserts every one is present, runnable and declares the paths it claims. It
// deliberately does NOT call any upstream: these manifests are static
// derivations of the main project's provider list, and only `ovh-anon` has a
// real acceptance run recorded separately.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';
import { fileURLToPath } from 'node:url';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const root = join(fileURLToPath(new URL('.', import.meta.url)), '..');
const pluginDir = join(root, 'examples', 'plugins');
const dir = await mkdtemp(join(tmpdir(), 'gateway-examples-'));
const adminToken = randomBytes(32).toString('hex');
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

/**
 * Every example manifest that must load, with the transport facts it asserts.
 * `auth` is the placement the manifest declares, `chat`/`models` the paths that
 * get appended to the source's own base URL.
 */
const expected = [
  { id: 'client-relay-v2', chat: 'v2/chat/completions', models: 'v2/user_info', auth: 'bearer' },
  { id: 'client-reverse-proxy', chat: 'api/chat', models: 'api/models', auth: 'header' },
  { id: 'gemini-aistudio', chat: 'v1beta/openai/chat/completions', models: 'v1beta/models', auth: 'bearer' },
  { id: 'qwenwork', chat: 'api/v1/chat/completions', models: 'api/v1/models', auth: 'bearer' },
  { id: 'zcode-china', chat: 'chat/completions', models: 'models', auth: 'bearer' },
  { id: 'zcode-intl', chat: 'chat/completions', models: 'models', auth: 'bearer' },
  { id: 'ovh-anon', chat: 'chat/completions', models: 'models', auth: 'none' },
  { id: 'pollinations', chat: 'openai', models: 'models', auth: 'none' },
  { id: 'kilo-gateway', chat: 'chat/completions', models: 'models', auth: 'none' },
];

const listen = server => new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server.address().port)));

try {
  const reserve = createServer();
  const port = await listen(reserve);
  await new Promise(resolve => resolve(reserve.close(resolve)));
  const base = `http://127.0.0.1:${port}`;
  const child = spawn(exe, [
    '--port', String(port),
    '--data-dir', join(dir, 'data'),
    '--key-file', join(dir, 'key'),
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
  const listed = await fetch(base + '/api/v1/plugins', { headers: admin }).then(r => r.json());

  // 1. Nothing may be skipped. A shipped example that fails to parse is a bug
  //    in the repository, not in the operator's configuration.
  assert.deepEqual(listed.skipped, [], 'no shipped example manifest may be skipped');
  pass('every shipped example manifest parses');

  // 2. Each expected manifest is present and runnable. `runnable` is the host's
  //    own verdict on whether the adapter can execute, so it must be true or
  //    the source would be rejected at creation time.
  for (const want of expected) {
    const plugin = listed.plugins.find(entry => entry.id === want.id);
    assert.ok(plugin, `missing example plugin ${want.id}`);
    assert.equal(plugin.runnable, true, `${want.id} must be runnable`);
    assert.equal(plugin.unavailable_reason, null, `${want.id} must not carry an unavailable reason`);
  }
  pass('every example plugin is runnable with no unavailable reason');

  // 3. The declared transport matches what the manifest claims. These paths are
  //    the whole point of a profile-only adapter, so a typo here would send
  //    requests to the wrong place while still looking configured.
  for (const want of expected) {
    const plugin = listed.plugins.find(entry => entry.id === want.id);
    const profile = plugin.protocol_profile;
    assert.equal(profile.chat_path, want.chat, `${want.id} chat_path`);
    assert.equal(profile.models_path, want.models, `${want.id} models_path`);
    assert.equal(profile.auth_placement, want.auth, `${want.id} auth_placement`);
  }
  pass('every example profile declares the paths and auth placement it documents');

  // 4. A no-credential example can be onboarded and probed without a secret,
  //    while a bearer example is refused without one. This pins the auth
  //    placement to actual behaviour rather than to the manifest text.
  const anon = await fetch(base + '/api/v1/sources', {
    method: 'POST', headers: admin,
    body: JSON.stringify({
      name: 'anon example', base_url: 'https://anon.example/v1', auth_kind: 'none',
      plugin_id: 'ovh-anon', enabled: true, allow_private: false, models: [],
    }),
  });
  assert.equal(anon.status, 201, await anon.text());
  const bearer = await fetch(base + '/api/v1/sources', {
    method: 'POST', headers: admin,
    body: JSON.stringify({
      name: 'bearer without secret', base_url: 'https://bearer.example/v1', auth_kind: 'bearer',
      plugin_id: 'gemini-aistudio', enabled: true, allow_private: false, models: [],
    }),
  });
  assert.equal(bearer.status, 400);
  assert.equal((await bearer.json()).error.code, 'SECRET_REQUIRED');
  pass('a credential-free example is onboardable while a bearer one still requires a secret');

  // 5. An unknown plugin id is refused rather than silently falling back.
  const unknown = await fetch(base + '/api/v1/sources', {
    method: 'POST', headers: admin,
    body: JSON.stringify({
      name: 'unknown', base_url: 'https://x.example/v1', auth_kind: 'none',
      plugin_id: 'no-such-adapter', enabled: true, allow_private: false, models: [],
    }),
  });
  assert.equal(unknown.status, 400);
  assert.equal((await unknown.json()).error.code, 'PLUGIN_NOT_AVAILABLE');
  pass('an unknown plugin id is refused instead of falling back');

  console.log(`RESULT ${checks} example plugin checks passed`);
} finally {
  for (const child of children) {
    if (child.exitCode === null) {
      const exited = new Promise(resolve => child.once('exit', resolve));
      child.kill();
      await exited;
    }
  }
  await rm(dir, { recursive: true, force: true });
}
