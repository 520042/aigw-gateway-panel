// Regression for the credential/destination snapshot mismatch:
// a request already in flight must never be retried with a NEW account's token
// against the OLD address. Both upstreams are local mocks.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-snapshot-'));
const adminToken = randomBytes(32).toString('hex');
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

// Upstream A: delays its 401 so the administrator can repoint the source first.
let releaseFirst401;
const first401Gate = new Promise(resolve => { releaseFirst401 = resolve; });
const seen = { a: [], b: [] };

const upstreamA = createServer(async (req, res) => {
  req.on('data', () => {});
  req.on('end', async () => {
    if (req.url === '/v1/models') {
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ object: 'list', data: [{ id: 'm' }] }));
    }
    seen.a.push({ auth: req.headers.authorization ?? null });
    // Hold the response until the test says "now answer 401". If the client
    // goes away first, stop quietly instead of throwing into the process.
    await first401Gate;
    if (res.writableEnded || res.destroyed) return;
    res.statusCode = 401;
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify({ error: { code: 'invalid_api_key' } }));
  });
});

const upstreamB = createServer((req, res) => {
  let body = '';
  req.on('data', c => (body += c));
  req.on('end', () => {
    if (req.url === '/v1/models') {
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ object: 'list', data: [{ id: 'm' }] }));
    }
    seen.b.push({ auth: req.headers.authorization ?? null });
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify({ choices: [{ index: 0, finish_reason: 'stop', message: { role: 'assistant', content: 'B answered' } }] }));
  });
});

// Minimal OAuth token endpoint so a subscription account exists with a token.
const oauth = createServer((req, res) => {
  let body = '';
  req.on('data', c => (body += c));
  req.on('end', () => {
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify({ access_token: 'token-B', refresh_token: 'rt-B', token_type: 'bearer', expires_in: 3600 }));
  });
});

const listen = s => new Promise(r => s.listen(0, '127.0.0.1', () => r(s.address().port)));

try {
  const portA = await listen(upstreamA);
  const portB = await listen(upstreamB);
  const portOauth = await listen(oauth);
  const reserve = createServer();
  const port = await listen(reserve);
  await new Promise(r => reserve.close(r));
  const base = `http://127.0.0.1:${port}`;
  const child = spawn(exe, ['--port', String(port), '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key')], {
    env: { ...process.env, GATEWAY_ADMIN_TOKEN: adminToken }, stdio: ['ignore', 'pipe', 'pipe'],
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
  const admin = { 'x-gateway-admin': adminToken, 'content-type': 'application/json' };
  const api = async (path, method = 'GET', body) => {
    const r = await fetch(base + '/api/v1' + path, { method, headers: admin, body: body === undefined ? undefined : JSON.stringify(body), signal: AbortSignal.timeout(20000) });
    const text = await r.text();
    let value = null;
    try { value = text ? JSON.parse(text) : null; } catch { value = text; }
    return { status: r.status, value };
  };

  // A subscription account whose token is "token-B".
  const account = await api('/subscriptions', 'POST', {
    platform: 'oauth2', name: 'B 账号', allow_private: true,
    credential: { kind: 'oauth2', token_endpoint: `http://127.0.0.1:${portOauth}/token`, client_id: 'c', refresh_token: 'rt-B' },
  });
  assert.equal(account.status, 201, JSON.stringify(account.value));
  const accountId = account.value.id;
  const refreshed = await api(`/subscriptions/${accountId}/refresh`, 'POST');
  assert.equal(refreshed.status, 200, JSON.stringify(refreshed.value));
  // Now the account holds token-B with a long expiry.
  const source = await api('/sources', 'POST', {
    name: 'S', base_url: `http://127.0.0.1:${portA}/v1`, auth_kind: 'bearer',
    secret: 'secret-A', models: ['m'], enabled: true, allow_private: true,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const sourceId = source.value.id;
  const key = await api('/keys', 'POST', { label: 'agent' });
  const client = { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' };

  // 1. Start a request that A will answer with a delayed 401, then repoint the
  //    source to B and bind B's account while the request is in flight.
  // Settle into a value immediately: an unsettled rejection here would surface
  // as an unhandled rejection while the test is doing other work.
  const inFlight = fetch(base + '/v1/chat/completions', {
    method: 'POST', headers: client,
    body: JSON.stringify({ model: 'm', messages: [{ role: 'user', content: 'hi' }] }),
    signal: AbortSignal.timeout(30000),
  }).then(
    async result => ({ status: result.status, body: await result.text() }),
    error => ({ status: 0, body: 'aborted: ' + (error?.message ?? 'unknown') }),
  );
  // Wait until A actually received the request.
  for (let i = 0; i < 100 && seen.a.length === 0; i++) await new Promise(r => setTimeout(r, 50));
  assert.equal(seen.a.length, 1, 'upstream A must receive the first attempt');

  // Bind the account first, then repoint the source: a linked source no longer
  // needs a local secret, which is exactly the case under test.
  const linked = await api(`/sources/${sourceId}/subscription`, 'PUT', { account_id: accountId });
  assert.equal(linked.status, 200, JSON.stringify(linked.value));
  const repointed = await api(`/sources/${sourceId}`, 'PUT', {
    name: 'S', base_url: `http://127.0.0.1:${portB}/v1`, auth_kind: 'bearer',
    models: ['m'], enabled: true, allow_private: true, clear_secret: true,
  });
  assert.equal(repointed.status, 200, JSON.stringify(repointed.value));

  // Release A's 401 and collect the outcome. A reset/aborted connection is an
  // acceptable failure mode here: the point is that the request does not
  // succeed against the stale destination.
  releaseFirst401();
  const { status, body } = await inFlight;
  assert.notEqual(status, 200, 'a repointed source must not silently succeed on the old destination: ' + body);

  // 2. The account's token must NOT have been sent to A, and A must not have
  //    received a second attempt on the old address.
  assert.equal(
    seen.a.some(entry => entry.auth === 'Bearer token-B'), false,
    'token-B must never be sent to the old address A'
  );
  assert.equal(seen.a.length, 1, 'no retry may be issued to the old destination');

  // 3. A fresh request now goes to B with B's token and succeeds.
  const fresh = await fetch(base + '/v1/chat/completions', {
    method: 'POST', headers: client,
    body: JSON.stringify({ model: 'm', messages: [{ role: 'user', content: 'hi' }] }),
    signal: AbortSignal.timeout(30000),
  });
  const freshBody = await fresh.text();
  assert.equal(fresh.status, 200, freshBody);
  assert.match(freshBody, /B answered/);
  assert.equal(seen.b.at(-1)?.auth, 'Bearer token-B', 'the new destination must receive the account token');
  pass('an in-flight request never carries the new token to the old address');

  console.log(`RESULT ${checks} snapshot checks passed`);
} finally {
  releaseFirst401?.();
  for (const child of children) {
    if (child.exitCode === null) {
      const exited = new Promise(resolve => child.once('exit', resolve));
      child.kill();
      await exited;
    }
  }
  for (const server of [upstreamA, upstreamB, oauth]) {
    await new Promise(resolve => server.close(resolve));
  }
  await rm(dir, { recursive: true, force: true });
}
