// Platform login: the console path that authorizes a client-reverse-proxy
// account. Covers the three calls the UI makes (start, poll, cancel) and proves
// a finished login becomes a stored account exactly once.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-login-ui-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

let seen = { starts: 0, polls: 0 };

// WorkBuddy's flow: the gateway asks for a redirect URL, then exchanges once the
// operator has authorised. The mock answers "not yet" first, then issues a token
// so the poll has to be repeated, like a real operator taking a few seconds.
let granted = false;
const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    if (req.url.includes('/v2/plugin/auth/state')) {
      seen.starts++;
      res.setHeader('content-type', 'application/json');
      const state = 'st-' + randomBytes(4).toString('hex');
      return res.end(JSON.stringify({
        data: {
          state,
          // The gateway refuses an authorize URL that leaves the platform origin.
          authUrl: 'https://www.workbuddy.cn/login?platform=workbuddy&state=' + state,
        },
      }));
    }
    if (req.url.includes('/v2/plugin/auth/token')) {
      seen.polls++;
      res.setHeader('content-type', 'application/json');
      // Polled with GET; the token is camelCase inside `data`, and "no token
      // yet" is an ordinary body rather than an error status.
      if (!granted) {
        return res.end(JSON.stringify({ data: {} }));
      }
      return res.end(JSON.stringify({
        data: { accessToken: 'at-' + randomBytes(8).toString('hex'), domain: 'www.workbuddy.cn' },
      }));
    }
    res.statusCode = 404;
    res.end('{}');
  });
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
    '--plugin-dir', pluginDir,
  ], {
    // The login connectors point at the real platform by default; this is the
    // documented override the gateway accepts so the flow can be exercised
    // against a local mock. It only accepts loopback origins.
    env: { ...process.env, GATEWAY_ADMIN_TOKEN: adminToken, GATEWAY_LOGIN_PLATFORM_BASE: `http://127.0.0.1:${upstreamPort}` },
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

  // An unimplemented platform must be refused rather than guessed at.
  const bogus = await api('/subscriptions/login', 'POST', { platform: 'not-a-platform', name: 'x' });
  assert.ok([400, 404].includes(bogus.status), JSON.stringify(bogus.value));
  pass('an unknown platform is refused instead of falling back');

  const started = await api('/subscriptions/login', 'POST', { platform: 'workbuddy', name: 'wb-console' });
  assert.ok([200, 201].includes(started.status), JSON.stringify(started.value));
  const flow = started.value;
  assert.ok(flow.login_id, JSON.stringify(flow));
  assert.ok(flow.instruction, 'the panel shows the instruction text');
  assert.equal(flow.platform, 'workbuddy');
  assert.ok(typeof flow.authorize_url === 'string' && flow.authorize_url.length > 0, JSON.stringify(flow));
  pass('starting a login returns an id and the authorize URL the panel shows');

  // Pending first: the operator has not finished on the platform yet.
  const pending = await api(`/subscriptions/login/${flow.login_id}`);
  assert.equal(pending.status, 200, JSON.stringify(pending.value));
  assert.equal(pending.value.status, 'pending');
  assert.ok(pending.value.authorize_url, 'a reloaded panel must recover the URL');
  assert.ok(pending.value.poll_after_ms > 0);
  pass('a pending poll returns the URL again and a retry interval');

  // Now the operator authorises upstream.
  granted = true;
  const done = await api(`/subscriptions/login/${flow.login_id}`);
  assert.equal(done.status, 200, JSON.stringify(done.value));
  assert.equal(done.value.status, 'authorized', JSON.stringify(done.value));
  const account = done.value.account;
  assert.ok(account && account.id, JSON.stringify(done.value));
  assert.equal(account.platform, 'workbuddy');
  assert.equal(account.name, 'wb-console');
  pass('finishing the login creates the account');

  // The flow is consumed: replaying it must not mint a second account.
  const replay = await api(`/subscriptions/login/${flow.login_id}`);
  assert.ok([410, 200].includes(replay.status));
  const listed = await api('/subscriptions');
  const count = listed.value.filter(item => item.name === 'wb-console').length;
  assert.equal(count, 1, `one grant must yield one account, saw ${count}`);
  pass('a consumed login cannot mint a second account');

  // Cancel path: the UI offers it, so it must work.
  const second = await api('/subscriptions/login', 'POST', { platform: 'workbuddy', name: 'wb-cancel' });
  const secondId = second.value.login_id;
  const cancelled = await api(`/subscriptions/login/${secondId}`, 'DELETE');
  assert.ok([200, 204].includes(cancelled.status), JSON.stringify(cancelled.value));
  const afterCancel = await api(`/subscriptions/login/${secondId}`);
  assert.equal(afterCancel.status, 410, JSON.stringify(afterCancel.value));
  pass('cancelling a login discards it');

  const names = (await api('/subscriptions')).value.map(item => item.name);
  assert.ok(!names.includes('wb-cancel'), names.join(','));
  pass('no account is created for a cancelled login');

  console.log(`RESULT ${checks} platform login checks passed`);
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
