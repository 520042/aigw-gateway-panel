// Real authorization flows against a simulated OAuth2 provider:
// PKCE authorization code (RFC 7636) and device code (RFC 8628).
// The provider verifies the S256 challenge itself, so a wrong verifier fails.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes, createHash } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-oauth-'));
const adminToken = randomBytes(32).toString('hex');
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

// ---- simulated provider state ---------------------------------------------
const codes = new Map();       // code -> { challenge, redirect, clientId, used }
const devices = new Map();     // device_code -> { approved: boolean, polls: number }
const issued = [];
let lastAuthorizeQuery = null;

const provider = createServer((req, res) => {
  let body = '';
  req.on('data', chunk => (body += chunk));
  req.on('end', () => {
    const url = new URL(req.url, 'http://127.0.0.1');
    const form = new URLSearchParams(body);

    if (url.pathname === '/authorize') {
      // Stand-in for the user's browser: remember the request, then redirect.
      lastAuthorizeQuery = Object.fromEntries(url.searchParams);
      const code = 'code_' + randomBytes(6).toString('hex');
      codes.set(code, {
        challenge: url.searchParams.get('code_challenge'),
        method: url.searchParams.get('code_challenge_method'),
        redirect: url.searchParams.get('redirect_uri'),
        clientId: url.searchParams.get('client_id'),
        used: false,
      });
      res.statusCode = 302;
      res.setHeader('location', `${url.searchParams.get('redirect_uri')}?code=${code}&state=${url.searchParams.get('state')}`);
      return res.end();
    }

    if (url.pathname === '/oauth/token' && form.get('grant_type') === 'refresh_token') {
      if (!String(form.get('refresh_token') ?? '').startsWith('rt-')) {
        res.statusCode = 400;
        res.setHeader('content-type', 'application/json');
        return res.end(JSON.stringify({ error: 'invalid_grant' }));
      }
      issued.push('refresh');
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({
        access_token: `at-refreshed-${issued.length}`,
        refresh_token: `rt-${issued.length}`,
        token_type: 'bearer',
        expires_in: 3600,
      }));
    }

    if (url.pathname === '/oauth/token' && form.get('grant_type') === 'authorization_code') {
      const entry = codes.get(form.get('code'));
      if (!entry || entry.used) {
        res.statusCode = 400;
        res.setHeader('content-type', 'application/json');
        return res.end(JSON.stringify({ error: 'invalid_grant' }));
      }
      // Recompute S256(verifier) exactly as the RFC requires.
      const verifier = form.get('code_verifier') ?? '';
      const computed = createHash('sha256').update(verifier).digest('base64url');
      const ok = entry.method === 'S256'
        && computed === entry.challenge
        && entry.clientId === form.get('client_id')
        && entry.redirect === form.get('redirect_uri');
      if (!ok) {
        res.statusCode = 400;
        res.setHeader('content-type', 'application/json');
        return res.end(JSON.stringify({ error: 'invalid_grant' }));
      }
      entry.used = true;
      issued.push('pkce');
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({
        access_token: 'at-pkce-1', refresh_token: 'rt-pkce-1', token_type: 'bearer', expires_in: 3600,
      }));
    }

    if (url.pathname === '/device/authorize') {
      const deviceCode = 'dev_' + randomBytes(6).toString('hex');
      devices.set(deviceCode, { approved: false, polls: 0 });
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({
        device_code: deviceCode, user_code: 'ABCD-1234',
        verification_uri: 'https://provider.example/activate', expires_in: 600, interval: 1,
      }));
    }

    if (url.pathname === '/oauth/token'
      && form.get('grant_type') === 'urn:ietf:params:oauth:grant-type:device_code') {
      const entry = devices.get(form.get('device_code'));
      if (!entry) {
        res.statusCode = 400;
        res.setHeader('content-type', 'application/json');
        return res.end(JSON.stringify({ error: 'expired_token' }));
      }
      entry.polls++;
      if (!entry.approved) {
        res.statusCode = 400;
        res.setHeader('content-type', 'application/json');
        return res.end(JSON.stringify({ error: 'authorization_pending' }));
      }
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({
        access_token: 'at-device-1', refresh_token: 'rt-device-1', token_type: 'bearer', expires_in: 1800,
      }));
    }

    if (url.pathname === '/approve') {
      const entry = devices.get(url.searchParams.get('device_code'));
      if (entry) entry.approved = true;
      return res.end('approved');
    }

    res.statusCode = 404;
    res.end('{}');
  });
});
const listen = server => new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server.address().port)));

try {
  const providerPort = await listen(provider);
  const reserve = createServer();
  const port = await listen(reserve);
  await new Promise(resolve => reserve.close(resolve));
  const base = `http://127.0.0.1:${port}`;
  const callbackUri = `${base}/api/v1/subscriptions/oauth/callback`;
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

  // 1. PKCE start returns an authorization URL carrying S256 + state.
  const started = await api('/subscriptions/oauth/pkce', 'POST', {
    name: 'PKCE 账号',
    authorize_endpoint: `http://127.0.0.1:${providerPort}/authorize`,
    token_endpoint: `http://127.0.0.1:${providerPort}/oauth/token`,
    client_id: 'gateway-client',
    scope: 'chat.read',
    redirect_uri: callbackUri,
    allow_private: true,
  });
  assert.equal(started.status, 200, JSON.stringify(started.value));
  const authUrl = new URL(started.value.authorization_url);
  assert.equal(authUrl.searchParams.get('response_type'), 'code');
  assert.equal(authUrl.searchParams.get('code_challenge_method'), 'S256');
  assert.ok(authUrl.searchParams.get('code_challenge').length >= 43);
  assert.ok(authUrl.searchParams.get('state'));
  assert.equal(authUrl.searchParams.get('scope'), 'chat.read');
  assert.ok(!JSON.stringify(started.value).includes('code_verifier'), 'the verifier must never leave the gateway');
  pass('PKCE start returns an S256 authorization URL and hides the verifier');

  // 2. A foreign redirect URI is refused before any request goes out.
  const foreign = await api('/subscriptions/oauth/pkce', 'POST', {
    name: 'bad', authorize_endpoint: `http://127.0.0.1:${providerPort}/authorize`,
    token_endpoint: `http://127.0.0.1:${providerPort}/oauth/token`,
    client_id: 'c', redirect_uri: 'https://attacker.example/steal', allow_private: true,
  });
  assert.equal(foreign.status, 400);
  assert.equal(foreign.value.error.code, 'REDIRECT_URI_NOT_CALLBACK');
  pass('a redirect URI that is not this gateway callback is refused');

  // 3. The provider's redirect completes the flow; the token becomes an account.
  const callback = await fetch(started.value.authorization_url, { redirect: 'manual' });
  assert.equal(callback.status, 302);
  const redirectTo = callback.headers.get('location');
  const landed = await fetch(redirectTo);
  const page = await landed.text();
  assert.equal(landed.status, 200, page);
  assert.match(page, /授权完成/);
  let accounts = await api('/subscriptions');
  const pkce = accounts.value.find(a => a.name === 'PKCE 账号');
  assert.ok(pkce, JSON.stringify(accounts.value));
  assert.equal(pkce.platform, 'oauth2');
  assert.equal(pkce.status, 'active');
  assert.ok(pkce.expires_at > Date.now());
  assert.ok(!JSON.stringify(pkce).includes('at-pkce-1'), 'access token must never be echoed');
  pass('the callback exchanges the code and stores an active account');

  // 4. The stored credential actually works: refresh rotates using the new token.
  const refreshed = await api(`/subscriptions/${pkce.id}/refresh`, 'POST');
  assert.equal(refreshed.status, 200, JSON.stringify(refreshed.value));
  assert.equal(refreshed.value.outcome, 'renewed');
  pass('the authorized account renews through its refresh token');

  // 5. Authorization codes are single use.
  const replay = await fetch(redirectTo);
  const replayPage = await replay.text();
  assert.match(replayPage, /授权失败/);
  assert.ok(!replayPage.includes('at-'));
  pass('replaying the callback cannot mint a second account');

  // 6. Device flow: pending until the user approves, then authorized.
  const device = await api('/subscriptions/oauth/device', 'POST', {
    name: '设备码账号',
    device_authorization_endpoint: `http://127.0.0.1:${providerPort}/device/authorize`,
    token_endpoint: `http://127.0.0.1:${providerPort}/oauth/token`,
    client_id: 'gateway-client',
    allow_private: true,
  });
  assert.equal(device.status, 200, JSON.stringify(device.value));
  assert.equal(device.value.user_code, 'ABCD-1234');
  assert.equal(device.value.verification_uri, 'https://provider.example/activate');
  const authId = device.value.authorization_id;
  const deviceCode = [...devices.keys()].at(-1);

  const pending = await api(`/subscriptions/oauth/device/${authId}`);
  assert.equal(pending.status, 200, JSON.stringify(pending.value));
  assert.equal(pending.value.status, 'pending');
  pass('device flow reports pending before the user approves');

  await fetch(`http://127.0.0.1:${providerPort}/approve?device_code=${deviceCode}`);
  const authorized = await api(`/subscriptions/oauth/device/${authId}`);
  assert.equal(authorized.status, 200, JSON.stringify(authorized.value));
  assert.equal(authorized.value.status, 'authorized');
  accounts = await api('/subscriptions');
  const deviceAccount = accounts.value.find(a => a.name === '设备码账号');
  assert.ok(deviceAccount, JSON.stringify(accounts.value));
  assert.equal(deviceAccount.status, 'active');
  pass('device flow creates an account once the user approves');

  // 7. A used authorization id cannot be polled again.
  const again = await api(`/subscriptions/oauth/device/${authId}`);
  assert.equal(again.status, 410);
  assert.equal(again.value.error.code, 'OAUTH_AUTHORIZATION_EXPIRED');
  pass('a consumed device authorization cannot be replayed');

  // 8. An unknown/expired authorization id is refused.
  const unknown = await api('/subscriptions/oauth/device/oauth_missing');
  assert.equal(unknown.status, 410);
  pass('unknown authorization ids are refused');

  // 9. Concurrent polls of the same device authorization must create exactly
  //    one account: the attempt is claimed atomically before any exchange.
  const concurrent = await api('/subscriptions/oauth/device', 'POST', {
    name: '并发账号',
    device_authorization_endpoint: `http://127.0.0.1:${providerPort}/device/authorize`,
    token_endpoint: `http://127.0.0.1:${providerPort}/oauth/token`,
    client_id: 'gateway-client',
    allow_private: true,
  });
  assert.equal(concurrent.status, 200, JSON.stringify(concurrent.value));
  const concurrentCode = [...devices.keys()].at(-1);
  await fetch(`http://127.0.0.1:${providerPort}/approve?device_code=${concurrentCode}`);
  const before = (await api('/subscriptions')).value.filter(a => a.name === '并发账号').length;
  const races = await Promise.all([
    api(`/subscriptions/oauth/device/${concurrent.value.authorization_id}`),
    api(`/subscriptions/oauth/device/${concurrent.value.authorization_id}`),
  ]);
  const statuses = races.map(r => r.status).sort();
  assert.deepEqual(statuses, [200, 410], 'exactly one poll may win: ' + JSON.stringify(statuses));
  const created = (await api('/subscriptions')).value.filter(a => a.name === '并发账号').length;
  assert.equal(created - before, 1, 'concurrent polls must create a single account');
  pass('concurrent device polls claim the attempt atomically');

  // 10. The callback tolerates a provider Referer (browsers send one) while a
  //     foreign Origin is still refused on other admin paths.
  const refererStart = await api('/subscriptions/oauth/pkce', 'POST', {
    name: 'Referer 账号',
    authorize_endpoint: `http://127.0.0.1:${providerPort}/authorize`,
    token_endpoint: `http://127.0.0.1:${providerPort}/oauth/token`,
    client_id: 'gateway-client',
    redirect_uri: callbackUri,
    allow_private: true,
  });
  const withReferer = await fetch(refererStart.value.authorization_url, { redirect: 'manual' });
  const callbackUrl = withReferer.headers.get('location');
  const callbackWithReferer = await fetch(callbackUrl, {
    headers: { referer: 'https://provider.example/authorize' },
  });
  const refererPage = await callbackWithReferer.text();
  assert.equal(callbackWithReferer.status, 200, refererPage);
  assert.match(refererPage, /授权完成/);
  // A foreign Origin on an ordinary admin endpoint is still rejected.
  const foreignOrigin = await fetch(base + '/api/v1/subscriptions', {
    headers: { 'x-gateway-admin': adminToken, origin: 'https://attacker.example' },
  });
  assert.equal(foreignOrigin.status, 403);
  pass('callback accepts a provider Referer; other admin paths keep same-origin');

  console.log(`RESULT ${checks} oauth checks passed`);
} finally {
  for (const child of children) {
    if (child.exitCode === null) {
      const exited = new Promise(resolve => child.once('exit', resolve));
      child.kill();
      await exited;
    }
  }
  await new Promise(resolve => provider.close(resolve));
  await rm(dir, { recursive: true, force: true });
}
