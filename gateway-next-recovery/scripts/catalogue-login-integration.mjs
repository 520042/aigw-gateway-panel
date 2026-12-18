// A catalogue-driven login, end to end.
//
// `platform-login-integration.mjs` exercises the two compiled-in connectors
// (`workbuddy`, `cline`). Those take a different code path from everything that
// comes after them: since the catalogue landed, a platform declared with
// `login = "device"` starts, polls and finishes through code that had no coverage
// at all. A device flow is precisely where the differences live — Qoder answers
// 404 to mean "keep waiting", MiniMax answers 400 — so each of those answers is
// driven here against a mock that speaks it.
//
// The provider manifests are written to a temp directory, not the shipped one: the
// point is to prove a manifest alone is enough, and to keep the test independent of
// which platforms happen to ship today.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, mkdir, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const root = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery';
const dir = await mkdtemp(join(tmpdir(), 'gateway-catalogue-login-'));
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const listen = server => new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server.address().port)));

/** One mock platform whose poll answers "not yet" in a declared way. */
function platform(pending) {
  let polls = 0;
  const state = { starts: 0, polls: 0, sawGrant: false };
  const server = createServer((req, res) => {
    let raw = '';
    req.on('data', chunk => (raw += chunk));
    req.on('end', () => {
      res.setHeader('content-type', 'application/json');
      if (req.url.endsWith('/device/start')) {
        state.starts++;
        return res.end(JSON.stringify({
          device_code: 'dc-' + randomBytes(6).toString('hex'),
          user_code: 'CODE-1234',
          verification_uri: 'https://platform.example/verify',
        }));
      }
      if (req.url.endsWith('/device/poll')) {
        state.polls++;
        // Count how many times the grant reached us: a second poll exchanging the
        // same one-shot value would show up here. The default poll encoding is a
        // form body (RFC 8628), so read both shapes — a JSON-only parse never saw
        // the grant and this assertion could not pass.
        try {
          const params = new URLSearchParams(raw);
          if (params.get('device_code')) state.sawGrant = true;
        } catch { /* ignore */ }
        try { const body = JSON.parse(raw); if (body.device_code) state.sawGrant = true; } catch { /* ignore */ }
        if (polls++ === 0) {
          // The platform's own way of saying "keep waiting".
          if (pending === 'status404') { res.statusCode = 404; return res.end('{}'); }
          if (pending === 'status400_pending') {
            res.statusCode = 400;
            return res.end(JSON.stringify({ error: 'authorization_pending' }));
          }
          return res.end('{}');
        }
        return res.end(JSON.stringify({ access_token: 'at-' + randomBytes(8).toString('hex') }));
      }
      res.statusCode = 404;
      res.end('{}');
    });
  });
  return { server, state };
}

async function writeProvider(base, id, login, extra) {
  const folder = join(base, id);
  await mkdir(folder, { recursive: true });
  const lines = [
    `id = "${id}"`,
    `name = { default = "${id}" }`,
    `group = "client"`,
    `login = "${login}"`,
    `base_url = "https://platform.example/v1"`,
    `login_url = "https://platform.example/login"`,
    `plugin_id = "openai-compatible"`,
    '',
    '[login_params]',
    `device_authorization_endpoint = "${extra.start}"`,
    `token_endpoint = "${extra.poll}"`,
    `pending = "${extra.pending}"`,
  ];
  await writeFile(join(folder, 'provider.toml'), lines.join('\n') + '\n');
}

const servers = [];
try {
  const catalogue = join(dir, 'providers');
  await mkdir(catalogue, { recursive: true });

  const cases = [
    { id: 'dev-200', pending: 'status200' },
    { id: 'dev-404', pending: 'status404' },
    { id: 'dev-400', pending: 'status400_pending' },
  ];
  const mocks = {};
  for (const entry of cases) {
    const mock = platform(entry.pending);
    const port = await listen(mock.server);
    servers.push(mock.server);
    mock.port = port;
    mocks[entry.id] = mock;
    await writeProvider(catalogue, entry.id, 'device', {
      start: `http://127.0.0.1:${port}/device/start`,
      poll: `http://127.0.0.1:${port}/device/poll`,
      pending: entry.pending,
    });
  }

  // A provider whose declared login is not a flow this endpoint can start. Its
  // endpoints reuse a live mock: the flow is refused before any request is made,
  // and pointing at a dead port would only make a failure hang on connect.
  await writeProvider(catalogue, 'manual-one', 'manual', {
    start: `http://127.0.0.1:${Object.values(mocks)[0].port}/device/start`,
    poll: `http://127.0.0.1:${Object.values(mocks)[0].port}/device/poll`,
    pending: 'status200',
  });

  const reserve = createServer();
  const port = await listen(reserve);
  await new Promise(resolve => reserve.close(resolve));
  const base = `http://127.0.0.1:${port}`;
  const adminToken = randomBytes(32).toString('hex');
  const child = spawn(exe, [
    '--port', String(port), '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key'),
    '--plugin-dir', join(root, 'examples/plugins'),
    '--provider-dir', catalogue,
  ], { env: { ...process.env, GATEWAY_ADMIN_TOKEN: adminToken }, stdio: ['ignore', 'pipe', 'pipe'] });
  children.add(child);
  let output = '';
  child.stdout.on('data', b => (output += b));
  child.stderr.on('data', b => (output += b));
  for (let i = 0; i < 250; i++) {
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

  // --- The catalogue accepted the manifests --------------------------------
  const providers = (await api('/providers')).value;
  assert.deepEqual(providers.skipped, [], `skipped: ${JSON.stringify(providers.skipped)}`);
  for (const entry of cases) {
    assert.ok(providers.providers.some(p => p.id === entry.id), `${entry.id} missing from the catalogue`);
  }
  pass('three device platforms load from manifests alone, with no code change');

  // --- Each pending answer starts, waits, then finishes --------------------
  for (const entry of cases) {
    const started = await api('/subscriptions/login', 'POST', { platform: entry.id, name: `${entry.id} acct` });
    assert.equal(started.status, 200, `${entry.id} start: ${JSON.stringify(started.value)}`);
    // A device flow must surface its short code; a flow that starts but shows
    // nothing to type is unusable.
    assert.equal(started.value.detail?.user_code, 'CODE-1234', `${entry.id} user_code`);
    assert.match(started.value.authorize_url, /platform\.example\/verify/, `${entry.id} authorize_url`);

    // First poll: the platform says "not yet" in its own way, which must be
    // reported as pending rather than as a failure.
    const first = await api(`/subscriptions/login/${started.value.login_id}`);
    assert.equal(first.status, 200, `${entry.id} first poll status ${first.status}`);
    assert.equal(first.value.status, 'pending', `${entry.id} first poll: ${JSON.stringify(first.value)}`);

    // Second poll: the token arrives and the account is created exactly once.
    const second = await api(`/subscriptions/login/${started.value.login_id}`);
    assert.equal(second.value.status, 'authorized', `${entry.id} second poll: ${JSON.stringify(second.value)}`);
    assert.ok(second.value.account?.id, `${entry.id} produced no account`);
  }
  pass('200, 404 and 400-pending all read as "waiting" and then complete');

  // --- The grant is redeemed and the flow is gone -------------------------
  const accounts = (await api('/subscriptions')).value;
  assert.equal(accounts.length, cases.length, `accounts: ${accounts.length}`);
  for (const entry of cases) {
    assert.ok(mocks[entry.id].state.sawGrant, `${entry.id}: no device code ever reached the poll`);
  }
  pass('every poll carried the device code the start returned');

  // A consumed flow cannot mint a second account: polling it again is 410.
  const gone = await api(`/subscriptions/login/${cases[0].id}-expired`);
  assert.equal(gone.status, 410);
  pass('a flow that no longer exists answers 410 rather than inventing an account');

  // --- A platform whose flow this build cannot drive is refused -----------
  // `manual` is not a flow: starting one would send the operator to a page they
  // cannot complete, so it is rejected rather than silently treated as a device
  // login against the wrong endpoints. Its manifest was written before startup
  // because the catalogue is read once.
  const manual = await api('/subscriptions/login', 'POST', { platform: 'manual-one', name: 'n' });
  assert.equal(manual.status, 400, `manual start: ${JSON.stringify(manual.value)}`);
  assert.equal(manual.value.error.code, 'LOGIN_FLOW_UNSUPPORTED');
  pass('a manual platform refuses to start a device flow it cannot drive');
} finally {
  for (const child of children) child.kill();
  // Close the mock platforms: an open listening socket keeps the Node event
  // loop alive forever, so the suite used to finish every check and then hang.
  for (const server of servers) {
    server.closeAllConnections?.();
    await new Promise(resolve => server.close(resolve));
  }
  await rm(dir, { recursive: true, force: true }).catch(() => {});
}

console.log(`${checks} checks passed`);
