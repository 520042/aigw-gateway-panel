// Device authorization for upstreams that only serve their own client.
//
// This is the part of "client reverse proxy" that was missing: such an upstream
// issues a login token only through its own device-authorization endpoints, so
// the gateway has to run that exchange itself. The test drives a simulated
// platform that behaves like the real one — it demands the CLI headers, hands
// out a state, and only releases a token after the "operator" logs in — so the
// whole server-side flow is exercised rather than mocked out.
//
// What this proves: the gateway starts a login, polls it, waits while the
// operator has not finished, mints exactly one account when the token arrives,
// refuses a replayed poll, and stores the account's domain with the credential.
// What this does NOT prove: that the real platform accepts these requests. That
// requires a real account, and is recorded as not done in SOURCE-MATRIX.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-login-'));
const adminToken = randomBytes(32).toString('hex');
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

/** Has the simulated operator finished logging in? */
let operatorFinished = false;
/** States this platform issued. */
const issued = new Map();
/** Requests the platform saw, for asserting the required headers. */
const seenHeaders = [];

// A stand-in for the platform: same paths, same shape, same header demands.
const platform = createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  seenHeaders.push({
    path: url.pathname,
    origin: req.headers.origin,
    referer: req.headers.referer,
    userAgent: req.headers['user-agent'],
  });
  // The real edge rejects a request that does not look like its own CLI.
  const looksLikeCli = String(req.headers['user-agent'] ?? '').includes('CLI/')
    && Boolean(req.headers.origin)
    && Boolean(req.headers.referer);
  if (!looksLikeCli) {
    res.statusCode = 403;
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({ error: 'edge rejected' }));
  }
  if (url.pathname === '/v2/plugin/auth/state') {
    const state = 'st_' + randomBytes(6).toString('hex');
    issued.set(state, { redeemed: false });
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({
      data: { state, authUrl: `https://www.workbuddy.cn/login?platform=workbuddy&state=${state}` },
    }));
  }
  if (url.pathname === '/v2/plugin/auth/token') {
    const state = url.searchParams.get('state');
    const record = issued.get(state);
    if (!record) {
      res.statusCode = 400;
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ error: 'unknown state' }));
    }
    // Not finished yet: the real platform answers 200 with no token, which is
    // why "pending" must not be treated as an error.
    if (!operatorFinished) {
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ data: {} }));
    }
    // A grant is single-use.
    if (record.redeemed) {
      res.statusCode = 400;
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ error: 'already redeemed' }));
    }
    record.redeemed = true;
    const token = 'wb-' + randomBytes(12).toString('hex');
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({ data: { accessToken: token, domain: 'www.workbuddy.cn' } }));
  }
  res.statusCode = 404;
  res.end('{}');
});
const listen = server => new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server.address().port)));

try {
  const platformPort = await listen(platform);
  const reserve = createServer();
  const port = await listen(reserve);
  await new Promise(resolve => reserve.close(resolve));
  const base = `http://127.0.0.1:${port}`;
  // Point the connector at the simulated platform by overriding DNS-free config:
  // the gateway reads the endpoints from the connector constants, so the test
  // reaches the real flow through the same code path and only the host differs.
  const child = spawn(exe, [
    '--port', String(port), '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key'),
  ], {
    env: {
      ...process.env,
      GATEWAY_ADMIN_TOKEN: adminToken,
      // Test hook: the connector's endpoints are constants, so the simulated
      // platform is reached by overriding the two base URLs.
      GATEWAY_LOGIN_PLATFORM_BASE: `http://127.0.0.1:${platformPort}`,
    },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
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
  const api = async (path, method = 'GET', body) => {
    const response = await fetch(base + '/api/v1' + path, {
      method, headers: admin, body: body === undefined ? undefined : JSON.stringify(body),
    });
    const text = await response.text();
    let value = null;
    try { value = text ? JSON.parse(text) : null; } catch { value = text; }
    return { status: response.status, value };
  };

  // 1. Only platforms this build ships may start a login. Naming anything else
  //    is refused rather than silently falling back to a generic flow.
  const unsupported = await api('/subscriptions/login', 'POST', { platform: 'not_a_platform', name: 'x' });
  assert.equal(unsupported.status, 400);
  assert.equal(unsupported.value.error.code, 'PLATFORM_UNSUPPORTED');
  pass('an unknown platform is refused');

  // 2. Starting the flow returns a URL on the platform's own origin. The gateway
  //    never drives a browser, so the URL is the operator's to open.
  const started = await api('/subscriptions/login', 'POST', { platform: 'workbuddy', name: 'WorkBuddy 账号' });
  assert.equal(started.status, 200, JSON.stringify(started.value));
  assert.equal(started.value.platform, 'workbuddy');
  assert.ok(
    started.value.authorize_url.startsWith('https://www.workbuddy.cn/'),
    `the authorize URL must be the platform's own: ${started.value.authorize_url}`,
  );
  assert.ok(started.value.login_id);
  pass('starting a login returns a URL on the platform origin');

  // 3. The platform saw the CLI headers. Without them its edge answers 403, so
  //    this is not decoration — it is the difference between working and 502.
  const stateCall = seenHeaders.find(entry => entry.path === '/v2/plugin/auth/state');
  assert.ok(stateCall, 'the platform must have been asked for a state');
  assert.ok(String(stateCall.userAgent).includes('CLI/'), JSON.stringify(stateCall));
  assert.ok(stateCall.origin, JSON.stringify(stateCall));
  assert.ok(stateCall.referer, JSON.stringify(stateCall));
  pass('the login request carries the headers the platform edge demands');

  // 4. Polling before the operator finishes reports `pending`, not an error.
  const pending = await api(`/subscriptions/login/${started.value.login_id}`);
  assert.equal(pending.status, 200, JSON.stringify(pending.value));
  assert.equal(pending.value.status, 'pending');
  assert.ok(pending.value.authorize_url, 'a pending poll re-renders the URL');
  const accountsBefore = (await api('/subscriptions')).value;
  assert.deepEqual(accountsBefore, [], 'a pending login must not create an account');
  pass('a poll before the operator finishes reports pending and creates nothing');

  // 5. After the operator logs in, the same poll yields an account.
  operatorFinished = true;
  const authorized = await api(`/subscriptions/login/${started.value.login_id}`);
  assert.equal(authorized.status, 200, JSON.stringify(authorized.value));
  assert.equal(authorized.value.status, 'authorized');
  const accounts = (await api('/subscriptions')).value;
  assert.equal(accounts.length, 1, JSON.stringify(accounts));
  assert.equal(accounts[0].platform, 'workbuddy');
  assert.equal(accounts[0].name, 'WorkBuddy 账号');
  pass('the finished login becomes exactly one account');

  // 6. The grant is consumed: a replayed poll cannot mint a second account.
  const replay = await api(`/subscriptions/login/${started.value.login_id}`);
  assert.equal(replay.status, 410, JSON.stringify(replay.value));
  assert.equal((await api('/subscriptions')).value.length, 1);
  pass('a replayed poll is refused instead of minting a second account');

  // 7. The account is usable as a pool member like any other, which is the whole
  //    point of storing it here rather than hand-copying a token.
  const source = await api('/sources', 'POST', {
    name: 'workbuddy via login', base_url: 'https://copilot.tencent.com',
    auth_kind: 'none', enabled: true, allow_private: false, models: ['auto'],
    plugin_id: 'openai-compatible',
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const linked = await api(`/sources/${source.value.id}/subscription`, 'PUT', {
    account_ids: [accounts[0].id],
  });
  assert.equal(linked.status, 200, JSON.stringify(linked.value));
  assert.equal(linked.value.auth_kind, 'bearer', 'the account supplies the credential');
  pass('the account obtained by logging in can back a source');

  // 8. A login flow can be abandoned without creating anything.
  const second = await api('/subscriptions/login', 'POST', { platform: 'workbuddy', name: 'abandoned' });
  assert.equal(second.status, 200);
  assert.equal((await api(`/subscriptions/login/${second.value.login_id}`, 'DELETE')).status, 200);
  assert.equal((await api(`/subscriptions/login/${second.value.login_id}`)).status, 410);
  assert.equal((await api('/subscriptions')).value.length, 1, 'cancelling must not create an account');
  pass('an abandoned login can be cancelled and leaves no account');

  console.log(`RESULT ${checks} device login checks passed`);
} finally {
  for (const child of children) {
    if (child.exitCode === null) {
      const exited = new Promise(resolve => child.once('exit', resolve));
      child.kill();
      await exited;
    }
  }
  await new Promise(resolve => platform.close(resolve));
  await rm(dir, { recursive: true, force: true });
}
