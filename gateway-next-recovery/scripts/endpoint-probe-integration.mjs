import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-endpoint-probe-'));
const token = randomBytes(32).toString('hex');
const children = new Set();
const hits = [];
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

// A deterministic upstream whose behaviour is chosen by the path, so we can
// exercise reachable / unauthorized / wrong-path without any real service.
const mock = createServer(async (req, res) => {
  hits.push({ path: req.url, auth: req.headers['x-api-key'] ?? req.headers.authorization ?? null });
  if (mock.mode === 'timeout') {
    // Simulate an HTTP-level timeout: the upstream answers, slowly.
    res.statusCode = 408;
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({ error: { code: 'timeout' } }));
  }
  if (req.url.startsWith('/v1/good')) {
    // The default profile sends `Authorization: Bearer`, so that is what we check.
    if (req.headers.authorization !== 'Bearer probe-secret') {
      res.statusCode = 401;
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ error: { code: 'invalid_api_key' } }));
    }
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({ object: 'list', data: [{ id: 'a' }, { id: 'b' }] }));
  }
  res.statusCode = 404;
  res.setHeader('content-type', 'application/json');
  res.end(JSON.stringify({ error: { code: 'not_found' } }));
});
mock.behave = mode => { mock.mode = mode; };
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
  const child = spawn(exe, ['--port', String(port), '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key')], {
    env: { ...process.env, GATEWAY_ADMIN_TOKEN: token }, stdio: ['ignore', 'pipe', 'pipe'],
  });
  children.add(child);
  let output = '';
  child.stdout.on('data', b => output += b);
  child.stderr.on('data', b => output += b);
  for (let i = 0; i < 150; i++) {
    if (child.exitCode !== null) throw new Error(output);
    try { if ((await fetch(base + '/healthz')).ok) break; } catch { /* wait */ }
    await new Promise(r => setTimeout(r, 80));
  }
  const admin = { 'x-gateway-admin': token, 'content-type': 'application/json' };
  const api = async (path, method = 'GET', body) => {
    const r = await fetch(base + '/api/v1' + path, { method, headers: admin, body: body === undefined ? undefined : JSON.stringify(body), signal: AbortSignal.timeout(20000) });
    const text = await r.text();
    return { status: r.status, value: text ? JSON.parse(text) : null };
  };

  const create = async (name, url, withSecret, options = {}) => {
    const payload = { name, base_url: url, auth_kind: withSecret ? 'bearer' : 'none', models: ['a'], enabled: true, allow_private: true };
    if (withSecret) payload.secret = 'probe-secret';
    if (options.allowPrivate === false) payload.allow_private = false;
    const r = await api('/sources', 'POST', payload);
    assert.equal(r.status, 201, JSON.stringify(r));
    return r.value.id;
  };

  const good = await create('good', `http://127.0.0.1:${mockPort}/v1/good`, true);
  const before = hits.length;
  let r = await api(`/sources/${good}/probe`, 'POST');
  assert.equal(r.status, 200, JSON.stringify(r));
  assert.equal(r.value.reachable, true);
  assert.equal(r.value.auth, 'ok');
  assert.equal(r.value.models_endpoint, 'ok');
  assert.equal(r.value.model_count, 2);
  assert.ok(r.value.duration_ms >= 0);
  assert.equal(r.value.error_code, null);
  assert.equal(r.value.status_applied, true);
  // The probe must hit the model list, not a completion endpoint.
  assert.equal(hits.length, before + 1);
  assert.match(hits.at(-1).path, /\/v1\/good\/models$/);
  pass('reachable endpoint reports a full probe report on the model list');

  // Bad credential: the transport answered, so the network is reachable and
  // only the credential is rejected — three distinct facts.
  const bad = await create('bad', `http://127.0.0.1:${mockPort}/v1/good`, false);
  r = await api(`/sources/${bad}/probe`, 'POST');
  assert.equal(r.status, 200);
  assert.equal(r.value.reachable, true);
  assert.equal(r.value.auth, 'rejected');
  assert.equal(r.value.models_endpoint, 'untested');
  assert.equal(r.value.error_code, 'upstream_authentication_failed');
  pass('missing credential is an HTTP-level rejection, not an unreachable network');

  // Wrong path: 404 means the network and credential were never judged.
  const wrong = await create('wrong', `http://127.0.0.1:${mockPort}/v1/absent`, true);
  r = await api(`/sources/${wrong}/probe`, 'POST');
  assert.equal(r.value.reachable, true);
  assert.equal(r.value.auth, 'unproven');
  assert.equal(r.value.models_endpoint, 'missing');
  assert.ok(r.value.error_code);
  pass('wrong path is reported as a missing model list, not an unreachable host');

  // DNS failure happens before any HTTP exchange: unreachable, not an error.
  const dns = await create('dns', 'http://gateway-does-not-exist.invalid/v1', true);
  r = await api(`/sources/${dns}/probe`, 'POST');
  assert.equal(r.value.reachable, false, JSON.stringify(r.value));
  assert.equal(r.value.auth, 'unproven');
  assert.equal(r.value.models_endpoint, 'untested');
  assert.ok(['source_dns_failed', 'source_dns_timeout'].includes(r.value.error_code), r.value.error_code);
  pass('DNS failure is classified as unreachable');
  // (Address-policy refusal at probe time needs a DNS name resolving to a
  // private address; the relay's GuardedResolver unit tests cover that path.)

  // HTTP 408/504: the upstream DID answer, so the network is reachable.
  mock.behave('timeout');
  const slow = await create('slow', `http://127.0.0.1:${mockPort}/v1/good`, true);
  r = await api(`/sources/${slow}/probe`, 'POST');
  mock.behave(null);
  assert.equal(r.value.reachable, true, JSON.stringify(r.value));
  assert.equal(r.value.auth, 'unproven');
  assert.equal(r.value.models_endpoint, 'error');
  assert.equal(r.value.error_code, 'upstream_response_timeout');
  pass('HTTP 408/504 counts as a reached upstream, not an unreachable network');

  // The probe updates the source health badge per axis, so the list reflects it.
  // (Checked before any source is disabled: saving resets health to "untested".)
  const list = await api('/sources');
  assert.equal(list.value.find(s => s.id === good).status, 'reachable');
  assert.equal(list.value.find(s => s.id === bad).status, 'auth_error');
  assert.equal(list.value.find(s => s.id === wrong).status, 'path_error');
  pass('probe results update the source health status per axis');

  // Disabled sources are refused instead of probed.
  await api(`/sources/${good}`, 'PUT', {
    name: 'good', base_url: `http://127.0.0.1:${mockPort}/v1/good`, auth_kind: 'none',
    secret: 'probe-secret', models: ['a'], enabled: false, allow_private: true,
  });
  r = await api(`/sources/${good}/probe`, 'POST');
  assert.equal(r.status, 409);
  assert.equal(r.value.error.code, 'SOURCE_DISABLED');
  pass('disabled source is not probed');

  // No chat request may be issued by a probe.
  const completions = hits.filter(h => /\/chat\/completions|\/completions$/.test(h.path));
  assert.equal(completions.length, 0);
  pass('probing never issues a completion request');

  console.log(`RESULT ${checks} endpoint probe checks passed`);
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
