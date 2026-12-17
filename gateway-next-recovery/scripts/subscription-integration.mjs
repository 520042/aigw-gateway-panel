// P4 subscription chain against a simulated OAuth2 platform:
// create account -> initial refresh -> link source -> model list -> client chat
// -> singleflight refresh under concurrency -> 401 retry-once -> restart keeps working.
// No real platform is involved: this proves the generic connector mechanics,
// which is exactly what REQUIREMENTS.md prescribes until real credentials exist.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-subscription-'));
const token = randomBytes(32).toString('hex');
const children = new Set();
let refreshCalls = 0;
const seenGrants = [];
let upstreamRejectNext = 0;
let currentAccessToken = 'at-initial';
const seenAuthorizations = [];
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const mock = createServer((req, res) => {
  let body = '';
  req.on('data', chunk => (body += chunk));
  req.on('end', () => {
    if (req.url === '/oauth/token') {
      const params = new URLSearchParams(body);
      seenGrants.push({ grant: params.get('grant_type'), refresh: params.get('refresh_token') });
      if (params.get('grant_type') !== 'refresh_token') {
        res.statusCode = 400;
        return res.end(JSON.stringify({ error: 'unsupported_grant_type' }));
      }
      if (params.get('refresh_token') === 'rt-revoked') {
        res.statusCode = 401;
        return res.end(JSON.stringify({ error: 'invalid_grant' }));
        // The 401 must surface as "re-authorize", never as a retriable error.
      }
      refreshCalls++;
      currentAccessToken = `at-${refreshCalls}`;
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({
        access_token: currentAccessToken,
        token_type: 'bearer',
        expires_in: 3600,
        refresh_token: `rt-${refreshCalls + 1}`,
      }));
    }
    if (req.url === '/v1/models') {
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ object: 'list', data: [{ id: 'sub-model' }] }));
    }
    if (req.url === '/v1/chat/completions') {
      seenAuthorizations.push(req.headers.authorization ?? null);
      if (upstreamRejectNext > 0) {
        upstreamRejectNext--;
        res.statusCode = 401;
        return res.end(JSON.stringify({ error: { code: 'invalid_api_key' } }));
      }
      if (req.headers.authorization !== `Bearer ${currentAccessToken}`) {
        res.statusCode = 401;
        return res.end(JSON.stringify({ error: { code: 'invalid_api_key' } }));
      }
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({
        choices: [{ index: 0, finish_reason: 'stop', message: { role: 'assistant', content: 'sub ok' } }],
      }));
    }
    res.statusCode = 404;
    res.end('{}');
  });
});
const listen = server => new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server.address().port)));

async function startGateway(dataDir, port) {
  const child = spawn(exe, ['--port', String(port), '--data-dir', dataDir, '--key-file', join(dataDir, '..', 'key')], {
    env: { ...process.env, GATEWAY_ADMIN_TOKEN: token }, stdio: ['ignore', 'pipe', 'pipe'],
  });
  children.add(child);
  let output = '';
  child.stdout.on('data', b => output += b);
  child.stderr.on('data', b => output += b);
  const base = `http://127.0.0.1:${port}`;
  for (let i = 0; i < 150; i++) {
    if (child.exitCode !== null) throw new Error(output);
    try { if ((await fetch(base + '/healthz')).ok) break; } catch { /* wait */ }
    await new Promise(r => setTimeout(r, 80));
  }
  return child;
}

const api = (base, adminToken) => async (path, method = 'GET', body) => {
  const r = await fetch(base + '/api/v1' + path, {
    method, headers: { 'x-gateway-admin': adminToken, 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(20000),
  });
  const text = await r.text();
  return { status: r.status, value: text ? JSON.parse(text) : null };
};

try {
  const mockPort = await listen(mock);
  const reserve = createServer();
  const port = await listen(reserve);
  await new Promise(resolve => reserve.close(resolve));
  const base = `http://127.0.0.1:${port}`;
  let child = await startGateway(join(dir, 'data'), port);
  const call = api(base, token);

  // 1. Create the account. No real platform: the endpoint is the local mock.
  const created = await call('/subscriptions', 'POST', {
    platform: 'oauth2',
    name: '模拟订阅',
    allow_private: true,
    credential: {
      kind: 'oauth2',
      token_endpoint: `http://127.0.0.1:${mockPort}/oauth/token`,
      client_id: 'gateway-client',
      refresh_token: 'rt-1',
    },
  });
  assert.equal(created.status, 201, JSON.stringify(created.value));
  const id = created.value.id;
  assert.equal(created.value.status, 'unknown');
  assert.ok(!JSON.stringify(created.value).includes('rt-1'), 'refresh token must never be echoed');
  pass('account created; credential material never echoed');

  // 2. Initial refresh obtains the first access token (the "authorization" step).
  const first = await call(`/subscriptions/${id}/refresh`, 'POST');
  assert.equal(first.status, 200, JSON.stringify(first.value));
  assert.equal(first.value.outcome, 'renewed');
  assert.equal(first.value.account.status, 'active');
  assert.equal(refreshCalls, 1);
  pass('initial authorization renews once and reports active');

  // 3. Link a source, sync its models through the account-backed credential.
  const source = await call('/sources', 'POST', {
    name: '订阅来源', base_url: `http://127.0.0.1:${mockPort}/v1`,
    auth_kind: 'none', models: [], enabled: true, allow_private: true,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const sourceId = source.value.id;
  const linked = await call(`/sources/${sourceId}/subscription`, 'PUT', { account_id: id });
  assert.equal(linked.status, 200, JSON.stringify(linked.value));
  const synced = await call(`/sources/${sourceId}/sync`, 'POST');
  assert.equal(synced.status, 200, JSON.stringify(synced.value));
  assert.deepEqual(synced.value.models, ['sub-model']);
  pass('model list rides the subscription credential');

  // 4. Client chat through the gateway uses the renewed token.
  const key = await call('/keys', 'POST', { label: 'agent' });
  const chat = await fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({ model: `sub-model@${sourceId}`, messages: [{ role: 'user', content: 'hi' }] }),
    signal: AbortSignal.timeout(20000),
  });
  const chatBody = await chat.text();
  assert.equal(chat.status, 200, chatBody);
  assert.equal(JSON.parse(chatBody).choices[0].message.content, 'sub ok');
  assert.ok(seenAuthorizations.at(-1)?.endsWith(currentAccessToken));
  pass('agent call authenticated with the current subscription token');

  // 5. Concurrent refreshes single-flight: three simultaneous manual refreshes
  //    must produce exactly ONE token request; the waiters reuse the renewal
  //    that happened while they were queued.
  const before = refreshCalls;
  const results = await Promise.all([
    call(`/subscriptions/${id}/refresh`, 'POST'),
    call(`/subscriptions/${id}/refresh`, 'POST'),
    call(`/subscriptions/${id}/refresh`, 'POST'),
  ]);
  for (const result of results) {
    assert.equal(result.status, 200, JSON.stringify(result.value));
    assert.ok(['renewed', 'already_fresh'].includes(result.value.outcome));
  }
  assert.equal(refreshCalls - before, 1, 'concurrent refreshes must produce one token request');
  pass('concurrent refreshes single-flight into one token request');

  // 6. Upstream 401 (token the provider no longer accepts) triggers exactly
  //    one refresh + one retry for a single client call.
  upstreamRejectNext = 1;
  const beforeRetry = refreshCalls;
  const retried = await fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({ model: `sub-model@${sourceId}`, messages: [{ role: 'user', content: 'hi' }] }),
    signal: AbortSignal.timeout(30000),
  });
  assert.equal(retried.status, 200, await retried.text());
  assert.equal(refreshCalls - beforeRetry, 1, 'the 401 retry must refresh exactly once');
  pass('upstream 401 on a subscription source refreshes once and retries');

  // 7. Revoked grant reports "re-authorize" instead of a generic failure.
  const revoked = await call('/subscriptions', 'POST', {
    platform: 'oauth2',
    name: '已撤销',
    allow_private: true,
    credential: { kind: 'oauth2', token_endpoint: `http://127.0.0.1:${mockPort}/oauth/token`, client_id: 'c', refresh_token: 'rt-revoked' },
  });
  const revokedId = revoked.value.id;
  const bad = await call(`/subscriptions/${revokedId}/refresh`, 'POST');
  assert.equal(bad.status, 401);
  assert.equal(bad.value.error.code, 'SUBSCRIPTION_RELOGIN_REQUIRED');
  assert.equal((await call('/subscriptions')).value.find(a => a.id === revokedId).status, 'invalid');
  pass('revoked grant surfaces as re-login-required and marks the account invalid');

  // 8. Restart: the encrypted credential survives and keeps working with no
  //    new token request.
  const callsBeforeRestart = refreshCalls;
  child.kill();
  await new Promise(resolve => child.once('exit', resolve));
  children.delete(child);
  child = await startGateway(join(dir, 'data'), port);
  const afterRestart = await fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({ model: `sub-model@${sourceId}`, messages: [{ role: 'user', content: 'hi' }] }),
    signal: AbortSignal.timeout(30000),
  });
  assert.equal(afterRestart.status, 200, await afterRestart.text());
  assert.equal(refreshCalls, callsBeforeRestart, 'restart must not trigger a token request');
  pass('restart keeps the subscription working from the encrypted state');

  // 9. Expired static token: listed as expired, chat refused with a clear code.
  const expired = await call('/subscriptions', 'POST', {
    platform: 'static_token',
    name: '过期静态令牌',
    credential: { kind: 'static_token', token: 'st-past', expires_at: 1 },
  });
  const list = await call('/subscriptions');
  assert.equal(list.value.find(a => a.id === expired.value.id).status, 'expired');
  const blocked = await call(`/sources/${sourceId}/subscription`, 'PUT', { account_id: expired.value.id });
  assert.equal(blocked.status, 200);
  const refused = await fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({ model: `sub-model@${sourceId}`, messages: [{ role: 'user', content: 'hi' }] }),
  });
  assert.equal(refused.status, 401);
  assert.equal((await refused.json()).error.code, 'SUBSCRIPTION_EXPIRED');
  pass('expired static credential is listed expired and refused before any upstream call');

  // 10. Linked enabled sources block deletion; unlinking restores it.
  await call(`/sources/${sourceId}/subscription`, 'PUT', { account_id: id });
  const blockedDelete = await call(`/subscriptions/${id}`, 'DELETE');
  assert.equal(blockedDelete.status, 409);
  assert.equal(blockedDelete.value.error.code, 'SUBSCRIPTION_IN_USE');
  await call(`/sources/${sourceId}/subscription`, 'PUT', { account_id: null });
  const deleted = await call(`/subscriptions/${id}`, 'DELETE');
  assert.equal(deleted.status, 204);
  pass('deletion requires unlinking enabled sources first');

  console.log(`RESULT ${checks} subscription chain checks passed`);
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
