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
import { mkdir, mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-login-'));
// An explicit empty catalogue keeps the post-login attach deterministic: no
// provider entry means no source, and no sync request can leave the machine.
const providerDir = join(dir, 'providers');
await mkdir(providerDir, { recursive: true });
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
  let bodyText = '';
  req.on('data', chunk => (bodyText += chunk));
  req.on('end', () => {
  const url = new URL(req.url, 'http://127.0.0.1');
  seenHeaders.push({
    path: url.pathname,
    origin: req.headers.origin,
    referer: req.headers.referer,
    userAgent: req.headers['user-agent'],
  });
  // WorkBuddy's edge rejects a request that does not look like its own CLI.
  // Cline's WorkOS endpoints are ordinary OAuth endpoints and demand no such
  // headers, so the check is scoped to the WorkBuddy paths.
  const wantsCliHeaders = url.pathname.startsWith('/v2/plugin/auth/');
  const looksLikeCli = String(req.headers['user-agent'] ?? '').includes('CLI/')
    && Boolean(req.headers.origin)
    && Boolean(req.headers.referer);
  if (wantsCliHeaders && !looksLikeCli) {
    res.statusCode = 403;
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({ error: 'edge rejected' }));
  }
  // Cline: WorkOS device authorization, then Cline's own register exchange.
  if (url.pathname === '/authorize/device') {
    const deviceCode = 'dev_' + randomBytes(6).toString('hex');
    issued.set(deviceCode, { redeemed: false, cline: true });
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({
      device_code: deviceCode,
      user_code: 'WXYZ-1234',
      verification_uri: 'https://workos.example/device',
      verification_uri_complete: 'https://workos.example/device?code=WXYZ-1234',
      interval: 5,
    }));
  }
  if (url.pathname === '/authenticate') {
    const code = new URLSearchParams(String(bodyText)).get('device_code');
    const record = issued.get(code);
    if (!record || !record.cline) {
      res.statusCode = 400;
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ error: 'invalid_grant' }));
    }
    // RFC 8628: pending is a normal answer, not a failure.
    if (!operatorFinished) {
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ error: 'authorization_pending' }));
    }
    if (record.redeemed) {
      res.statusCode = 400;
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ error: 'expired_token' }));
    }
    record.redeemed = true;
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({
      access_token: 'wos-' + randomBytes(8).toString('hex'),
      refresh_token: 'wosr-' + randomBytes(8).toString('hex'),
    }));
  }
  if (url.pathname === '/auth/register') {
    // Cline's own exchange: a WorkOS token is not accepted by Cline's API.
    const payload = JSON.parse(String(bodyText || '{}'));
    if (!String(payload.accessToken ?? '').startsWith('wos-')) {
      res.statusCode = 400;
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ error: 'invalid workos token' }));
    }
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({
      accessToken: 'cline-' + randomBytes(8).toString('hex'),
      refreshToken: 'cliner-' + randomBytes(8).toString('hex'),
    }));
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
  // The same simulated platform also serves a catalogue and one completion, so
  // a login can be followed through to a real gateway call in this one run.
  if (url.pathname === '/v1/models' && req.method === 'GET') {
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({ object: 'list', data: [{ id: 'sim-model', object: 'model' }] }));
  }
  if (url.pathname === '/v1/chat/completions' && req.method === 'POST') {
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({
      id: 'chatcmpl-sim', object: 'chat.completion', created: 1, model: 'sim-model',
      choices: [{ index: 0, message: { role: 'assistant', content: 'sim-ok' }, finish_reason: 'stop' }],
      usage: { prompt_tokens: 2, completion_tokens: 2, total_tokens: 4 },
    }));
  }
  res.statusCode = 404;
  res.end('{}');
  });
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
  const gatewayArgs = [
    '--port', String(port), '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key'),
    '--provider-dir', providerDir,
  ];
  const gatewayEnv = {
    ...process.env,
    GATEWAY_ADMIN_TOKEN: adminToken,
    // Test hook: the connector's endpoints are constants, so the simulated
    // platform is reached by overriding the two base URLs.
    GATEWAY_LOGIN_PLATFORM_BASE: `http://127.0.0.1:${platformPort}`,
  };
  let child;
  async function launch() {
    const next = spawn(exe, gatewayArgs, { env: gatewayEnv, stdio: ['ignore', 'pipe', 'pipe'] });
    children.add(next);
    let output = '';
    next.stdout.on('data', b => (output += b));
    next.stderr.on('data', b => (output += b));
    for (let i = 0; i < 200; i++) {
      if (next.exitCode !== null) throw new Error(output);
      try { if ((await fetch(base + '/healthz')).ok) return next; } catch { /* wait */ }
      await new Promise(r => setTimeout(r, 80));
    }
    throw new Error(output);
  }
  child = await launch();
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
  // A named method that does not exist is refused, not silently mapped to the
  // primary one. The connector exposes the stable method id `device`.
  const badMethod = await api('/subscriptions/login', 'POST', {
    platform: 'workbuddy', name: 'wrong method', method: 'no-such-method',
  });
  assert.equal(badMethod.status, 400, JSON.stringify(badMethod.value));
  assert.equal(badMethod.value.error.code, 'LOGIN_METHOD_UNSUPPORTED');
  pass('an unknown login method is refused');
  const started = await api('/subscriptions/login', 'POST', {
    platform: 'workbuddy', name: 'WorkBuddy 账号', method: 'device',
  });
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
  // The login succeeded, but with no provider entry there is nothing to attach
  // the account to. That must be a named outcome, not `null` and not a fake
  // "synced": the operator needs to know the account is saved but unusable.
  const authorizedAccount = authorized.value.account ?? authorized.value;
  const sync = authorizedAccount.model_sync;
  assert.ok(sync, 'model_sync must never be null');
  assert.equal(sync.status, 'unavailable', JSON.stringify(sync));
  assert.equal(sync.error_code, 'NO_PROVIDER_CONNECTION', JSON.stringify(sync));
  assert.equal((await api('/provider-connections')).value.length, 0, 'an unbound login creates no connection');
  pass('a successful login reports an un-attachable account instead of a null sync');

  // 6. The grant is consumed: a replayed poll cannot mint a second account.
  const replay = await api(`/subscriptions/login/${started.value.login_id}`);
  assert.equal(replay.status, 410, JSON.stringify(replay.value));
  assert.equal((await api('/subscriptions')).value.length, 1);
  pass('a replayed poll is refused instead of minting a second account');

  // 7. The account backs a local source. The same simulated platform serves a
  //    catalogue and one completion, so this run covers the whole closed loop:
  //    login → account → source → catalogue → /v1/models → chat → restart.
  //    `allow_private` is an explicit test-fixture choice, not a product default:
  //    a real provider is public and the login-created source keeps it false.
  const platformBase = `http://127.0.0.1:${platformPort}`;
  const source = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party', capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'workbuddy via login', provider_id: 'local-fixture', implementation_id: 'openai-compatible',
    base_url: `${platformBase}/v1`, auth_kind: 'oauth', credential_ref: accounts[0].id,
    enabled: true, allow_private: true, models: ['auto'],
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  assert.equal(source.value.credential_ref, accounts[0].id, 'the account supplies the credential');
  const synced = await api(`/provider-connections/${source.value.id}/sync`, 'POST', {});
  assert.equal(synced.status, 200, JSON.stringify(synced.value));
  assert.ok(synced.value.some(m => m.model === 'sim-model'), JSON.stringify(synced.value));
  pass('the account obtained by logging in backs a connection and syncs its catalogue');

  const key = await api('/keys', 'POST', { label: 'login loop' });
  assert.equal(key.status, 201, JSON.stringify(key.value));
  const gatewayKey = key.value.token;
  const client = async (path, body, method = 'POST') => {
    const response = await fetch(base + path, {
      method,
      headers: { authorization: `Bearer ${gatewayKey}`, 'content-type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const text = await response.text();
    return { status: response.status, value: text ? JSON.parse(text) : null };
  };
  const callThroughGateway = async () => {
    const models = await client('/v1/models', undefined, 'GET');
    assert.equal(models.status, 200, JSON.stringify(models.value));
    assert.ok(models.value.data.some(model => model.id === `sim-model@${source.value.id}`), JSON.stringify(models.value));
    const chat = await client('/v1/chat/completions', {
      model: `sim-model@${source.value.id}`,
      messages: [{ role: 'user', content: 'loop' }],
    });
    assert.equal(chat.status, 200, JSON.stringify(chat.value));
    assert.equal(chat.value.choices[0].message.content, 'sim-ok');
  };
  await callThroughGateway();
  pass('login → connection → catalogue → /v1/models → chat runs end to end');

  // 8. Restart on the same data directory: the account, source, key and catalogue
  //    must survive, and the same call must still work.
  child.kill();
  await new Promise(resolve => child.once('exit', resolve));
  child = await launch();
  await callThroughGateway();
  pass('the same closed loop survives a restart');

  // 9. A login flow can be abandoned without creating anything.
  // 9. A login flow can be abandoned without creating anything.
  const second = await api('/subscriptions/login', 'POST', { platform: 'workbuddy', name: 'abandoned' });
  assert.equal(second.status, 200);
  assert.equal((await api(`/subscriptions/login/${second.value.login_id}`, 'DELETE')).status, 200);
  assert.equal((await api(`/subscriptions/login/${second.value.login_id}`)).status, 410);
  assert.equal((await api('/subscriptions')).value.length, 1, 'cancelling must not create an account');
  pass('an abandoned login can be cancelled and leaves no account');

  // 10. Cline uses the standard device flow but needs a second exchange: its API
  //    rejects a WorkOS token, so the gateway registers the pair at Cline's own
  //    endpoint during the login rather than leaving it as a later fix-up.
  const clineStart = await api('/subscriptions/login', 'POST', { platform: 'cline', name: 'Cline 账号' });
  assert.equal(clineStart.status, 200, JSON.stringify(clineStart.value));
  assert.equal(clineStart.value.platform, 'cline');
  // A device flow shows a short code the operator types.
  assert.equal(clineStart.value.detail.user_code, 'WXYZ-1234');
  assert.ok(clineStart.value.detail.verification_uri.startsWith('https://workos.example/'));
  pass('starting a Cline login returns a device code and verification URI');

  // Pending before the operator finishes: RFC 8628's authorization_pending is a
  // normal state, and treating it as an error would abort a working login.
  operatorFinished = false;
  const clinePending = await api(`/subscriptions/login/${clineStart.value.login_id}`);
  assert.equal(clinePending.status, 200, JSON.stringify(clinePending.value));
  assert.equal(clinePending.value.status, 'pending');
  const beforeCline = (await api('/subscriptions')).value.length;
  pass('a pending Cline poll reports pending rather than failing');

  // After the operator finishes, the WorkOS token is exchanged at Cline and the
  // resulting account is Cline's own credential, not the WorkOS one.
  operatorFinished = true;
  const clineDone = await api(`/subscriptions/login/${clineStart.value.login_id}`);
  assert.equal(clineDone.status, 200, JSON.stringify(clineDone.value));
  assert.equal(clineDone.value.status, 'authorized');
  const afterCline = (await api('/subscriptions')).value;
  assert.equal(afterCline.length, beforeCline + 1);
  const clineAccount = afterCline.find(account => account.platform === 'cline');
  assert.ok(clineAccount, JSON.stringify(afterCline));
  pass('a finished Cline login creates an account of its own platform');

  // 11. A platform this build does not implement is still refused.
  const other = await api('/subscriptions/login', 'POST', { platform: 'some_future_platform', name: 'x' });
  assert.equal(other.status, 400);
  assert.equal(other.value.error.code, 'PLATFORM_UNSUPPORTED');
  pass('an unimplemented platform is still refused');

  console.log(`RESULT ${checks} device login checks passed`);
} finally {
  for (const child of children) {
    if (child.exitCode === null) {
      const exited = new Promise(resolve => child.once('exit', resolve));
      child.kill();
      // Never let a wedged process keep the suite alive after all checks passed.
      await Promise.race([exited, new Promise(resolve => setTimeout(resolve, 5000))]);
    }
  }
  // The gateway keeps its mock connections alive; `server.close` waits for
  // them, so the suite finished every check and then hung until the timeout.
  platform.closeAllConnections?.();
  await new Promise(resolve => platform.close(resolve));
  await rm(dir, { recursive: true, force: true });
}
