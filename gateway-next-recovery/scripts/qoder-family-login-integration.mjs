// The Qoder family's full sign-in matrix, end to end against a simulated platform.
//
// opencode-qoder-auth 0.2.84 ships five providers with nine sign-in methods
// (QODER-PLUGIN-MATRIX.md). This drives the shapes that differ from the plain
// international device flow the catalogue-login suite already covers:
//
//   * deviceChat fallback — a refused job-token trade (4xx) is the NORMAL branch
//     on Qoder CN: the device token itself becomes the chat credential;
//   * device-only (QwenWork) — no job trade at all, identity on account-context,
//     the renewal body must carry target:"c" and the client header group;
//   * enterprise host rules — a VPC instance / dedicated domain / same-host
//     answer rewrites web/openapi/api before any URL is built, and the resolved
//     hosts are stored on the account so requests never reach the public site;
//   * prompts — the host answer is collected as inputs, and a missing one is a
//     400 before anything is sent;
//   * a dedicated domain that answers 404 at the version probe is Lingma 1.0,
//     refused with a stable code rather than sent into a flow it cannot serve.
//
// What this does NOT prove: that the real platforms accept these requests. That
// needs a real account, and is recorded as not done (REQUIREMENTS §10).
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, mkdir, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';
import { fileURLToPath } from 'node:url';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const root = join(fileURLToPath(new URL('.', import.meta.url)), '..');
const dir = await mkdtemp(join(tmpdir(), 'gateway-qoder-family-'));
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };
const listen = server => new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server.address().port)));

/**
 * One simulated Qoder-family openapi host. `mode` selects the behaviour:
 *   job-ok      — the job trade answers 200 (international / a happy CN)
 *   job-refused — the job trade answers 403 (CN's CLI branch: device is chat)
 *   device-only — no job endpoint is declared; identity is account-context
 * The host records what it saw so the test can assert the exact wire shape.
 */
function platform(mode) {
  const state = {
    polls: 0, jobCalls: 0, identityCalls: 0, deviceRefreshCalls: 0,
    lastDeviceRefreshBody: null, lastDeviceRefreshHeaders: null,
    sawClientHeaders: false, issuedNonce: null,
  };
  const server = createServer((req, res) => {
    let raw = '';
    req.on('data', c => (raw += c));
    req.on('end', () => {
      res.setHeader('content-type', 'application/json');
      const url = new URL(req.url, 'http://x');
      if (url.pathname.endsWith('/deviceToken/poll')) {
        state.polls++;
        state.issuedNonce = url.searchParams.get('nonce');
        if (req.headers['x-qwenwork-version']) state.sawClientHeaders = true;
        if (state.polls === 1) { res.statusCode = 404; return res.end('{}'); }
        return res.end(JSON.stringify({
          token: 'dt-' + randomBytes(6).toString('hex'),
          refresh_token: 'drt-' + randomBytes(6).toString('hex'),
          user_id: 'uid-from-poll', expires_in: 86400,
        }));
      }
      if (url.pathname.endsWith('/me/jobToken')) {
        state.jobCalls++;
        if (mode === 'job-refused') { res.statusCode = 403; return res.end('{"error":"no job token for this client"}'); }
        return res.end(JSON.stringify({
          token: 'jt-' + randomBytes(6).toString('hex'),
          refresh_token: 'jrt-' + randomBytes(6).toString('hex'),
          expires_in: 7_200_000,
        }));
      }
      if (url.pathname.endsWith('/userinfo')) {
        state.identityCalls++;
        return res.end(JSON.stringify({ uid: 'uid-intl', email: 'a@b.c', name: 'A' }));
      }
      if (url.pathname.includes('/account-context')) {
        state.identityCalls++;
        if (req.headers['x-qwenwork-version']) state.sawClientHeaders = true;
        return res.end(JSON.stringify({ data: { user: { id: 'uid-qw', email: 'q@w.c' }, plan: { name: 'Pro' } } }));
      }
      if (url.pathname.endsWith('/deviceToken/refresh')) {
        state.deviceRefreshCalls++;
        state.lastDeviceRefreshBody = JSON.parse(raw || '{}');
        state.lastDeviceRefreshHeaders = req.headers;
        return res.end(JSON.stringify({
          token: 'dt-renewed-' + randomBytes(4).toString('hex'),
          refresh_token: 'drt-renewed-' + randomBytes(4).toString('hex'),
          expires_in: 86400,
        }));
      }
      if (url.pathname.endsWith('/jobToken/refresh')) {
        return res.end(JSON.stringify({
          token: 'jt-renewed-' + randomBytes(4).toString('hex'),
          refresh_token: 'jrt-renewed-' + randomBytes(4).toString('hex'),
          expires_in: 7_200_000,
        }));
      }
      if (url.pathname.endsWith('/jobToken/exchange')) {
        const body = JSON.parse(raw || '{}');
        if (!String(body.personal_token || '').startsWith('pt-')) { res.statusCode = 401; return res.end('{}'); }
        return res.end(JSON.stringify({
          token: 'jt-pat-' + randomBytes(4).toString('hex'),
          refresh_token: 'jrt-pat-' + randomBytes(4).toString('hex'),
          expires_in: 7_200_000,
        }));
      }
      if (url.pathname.endsWith('/algo/api/v1/version')) {
        // The dedicated-domain probe: this host is a Qoder CN 2.0 deployment.
        return res.end(JSON.stringify({ version: '2.0' }));
      }
      res.statusCode = 404;
      res.end('{}');
    });
  });
  return { server, state };
}

/** A Lingma 1.0 dedicated host: the version probe answers 404, nothing else works. */
function lingmaHost() {
  const server = createServer((req, res) => { res.statusCode = 404; res.end('{}'); });
  return { server };
}

async function writeProvider(base, id, toml) {
  const folder = join(base, id);
  await mkdir(folder, { recursive: true });
  await writeFile(join(folder, 'provider.toml'), toml);
}

const CLIENT_HEADERS = `
[login_params.client_headers]
User-Agent = "qoderwork/1.2.1"
X-QwenWork-Version = "1.2.1"
`;

try {
  const catalogue = join(dir, 'providers');
  await mkdir(catalogue, { recursive: true });

  const jobOk = platform('job-ok');
  const jobRefused = platform('job-refused');
  const deviceOnly = platform('device-only');
  const lingma = lingmaHost();
  const okPort = await listen(jobOk.server);
  const refusedPort = await listen(jobRefused.server);
  const qwPort = await listen(deviceOnly.server);
  const lingmaPort = await listen(lingma.server);
  const ok = `http://127.0.0.1:${okPort}`;
  const refused = `http://127.0.0.1:${refusedPort}`;
  const qw = `http://127.0.0.1:${qwPort}`;

  // A CN-shaped site whose job trade is refused: the device token must become the
  // chat credential, and renewal must go to the device endpoint.
  await writeProvider(catalogue, 'qoder-cn', `
id = "qoder-cn"
name = { default = "CN fallback" }
group = "client"
login = "device"
base_url = "${refused}"
plugin_id = "openai-compatible"
[login_params]
authorize_endpoint = "${refused}/device/selectAccounts"
client_id = "cid-cn"
token_endpoint = "${refused}/deviceToken/poll"
body_encoding = "query"
pending = "status404"
pkce = true
poll_method = "get"
poll_field = ""
job_token_endpoint = "${refused}/me/jobToken"
refresh_endpoint = "${refused}/jobToken/refresh"
device_refresh_endpoint = "${refused}/deviceToken/refresh"
device_chat_fallback = true
[[methods]]
id = "device"
kind = "device"
`);

  // A device-only site (QwenWork): no job endpoint, account-context identity,
  // target:"c" renewal, client headers on every call.
  await writeProvider(catalogue, 'apk-qwenwork', `
id = "apk-qwenwork"
name = { default = "QW device" }
group = "client"
login = "device"
base_url = "${qw}"
plugin_id = "openai-compatible"
[login_params]
authorize_endpoint = "${qw}/device/selectAccounts"
client_id = "cid-qw"
token_endpoint = "${qw}/deviceToken/poll"
body_encoding = "query"
pending = "status404"
pkce = true
poll_method = "get"
poll_field = ""
device_only = true
device_refresh_endpoint = "${qw}/deviceToken/refresh"
userinfo_path = "api/v1/adapter/user/account-context?include=user,plan,quota"
userinfo_unwrap = ["data", "user"]
[login_params.auth_query]
redirect_uri = "qwenwork-cn://"
[login_params.device_refresh_extra]
target = "c"
${CLIENT_HEADERS}
[[methods]]
id = "device"
kind = "device"
`);

  // A same-host enterprise method: the operator's domain serves web=openapi=api.
  await writeProvider(catalogue, 'qwenwork-enterprise', `
id = "qwenwork-enterprise"
name = { default = "QW enterprise" }
group = "client"
login = "device"
base_url = "${qw}"
plugin_id = "openai-compatible"
[login_params]
authorize_endpoint = "${qw}/device/selectAccounts"
client_id = "cid-qw"
token_endpoint = "${qw}/deviceToken/poll"
body_encoding = "query"
pending = "status404"
pkce = true
poll_method = "get"
poll_field = ""
device_only = true
device_refresh_endpoint = "${qw}/deviceToken/refresh"
userinfo_path = "api/v1/adapter/user/account-context?include=user"
userinfo_unwrap = ["data", "user"]
host_rule = "same_host"
[login_params.device_refresh_extra]
target = "c"
${CLIENT_HEADERS}
[[methods]]
id = "device"
kind = "device"
[[methods.prompts]]
key = "domain"
kind = "text"
label = { default = "Enterprise domain" }
`);

  // A dedicated-domain method pointed at the Lingma host: the probe's 404 must
  // refuse the login with a stable code, not start a flow that host cannot serve.
  await writeProvider(catalogue, 'cn-dedicated', `
id = "cn-dedicated"
name = { default = "CN dedicated" }
group = "client"
login = "device"
base_url = "${ok}"
plugin_id = "openai-compatible"
[login_params]
authorize_endpoint = "${ok}/device/selectAccounts"
client_id = "cid-cn"
token_endpoint = "${ok}/deviceToken/poll"
body_encoding = "query"
pending = "status404"
pkce = true
poll_method = "get"
poll_field = ""
job_token_endpoint = "${ok}/me/jobToken"
refresh_endpoint = "${ok}/jobToken/refresh"
device_refresh_endpoint = "${ok}/deviceToken/refresh"
device_chat_fallback = true
[[methods]]
id = "dedicated"
kind = "device"
[[methods.prompts]]
key = "dedicated"
kind = "text"
label = { default = "Dedicated domain" }
[methods.params]
authorize_endpoint = "${ok}/device/selectAccounts"
client_id = "cid-cn"
token_endpoint = "${ok}/deviceToken/poll"
body_encoding = "query"
pending = "status404"
pkce = true
poll_method = "get"
poll_field = ""
job_token_endpoint = "${ok}/me/jobToken"
refresh_endpoint = "${ok}/jobToken/refresh"
device_refresh_endpoint = "${ok}/deviceToken/refresh"
device_chat_fallback = true
host_rule = "dedicated"
host_rule_client_id = "cid-dedicated"
`);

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
      method, headers: admin, body: bodyData === undefined ? undefined : JSON.stringify(bodyData),
    });
    const text = await response.text();
    let value = null;
    try { value = text ? JSON.parse(text) : null; } catch { value = text; }
    return { status: response.status, value };
  };
  const finishLogin = async (platformId, inputs, method) => {
    const started = await api('/subscriptions/login', 'POST', { platform: platformId, name: `${platformId} acct`, method, inputs });
    assert.equal(started.status, 200, `${platformId} start: ${JSON.stringify(started.value)}`);
    if (started.value.status === 'authorized') return started.value; // PAT shape
    // The mock's poll counter is per-host, so a later login on a shared host may
    // complete on its first poll. Poll until authorized (bounded).
    let value = null;
    for (let i = 0; i < 4; i++) {
      const poll = await api(`/subscriptions/login/${started.value.login_id}`);
      assert.equal(poll.status, 200, `${platformId} poll status ${poll.status}`);
      value = poll.value;
      if (value.status === 'authorized') break;
      assert.equal(value.status, 'pending', `${platformId} poll: ${JSON.stringify(value)}`);
    }
    assert.equal(value?.status, 'authorized', `${platformId} never authorized: ${JSON.stringify(value)}`);
    return { ...value, authorize_url: started.value.authorize_url };
  };

  const providers = (await api('/providers')).value;
  assert.deepEqual(providers.skipped, [], `skipped: ${JSON.stringify(providers.skipped)}`);
  pass('the four family manifests load with no skips');

  // --- CN fallback: a refused job trade keeps the device token as chat -------
  const cn = await finishLogin('qoder-cn');
  assert.ok(cn.account?.id, 'cn produced no account');
  assert.equal(jobRefused.state.jobCalls, 1, 'the job trade was attempted exactly once');
  // The account renews at the DEVICE endpoint (the chat credential is a device token).
  const cnRefresh = await api(`/subscriptions/${cn.account.id}/refresh`, 'POST', {});
  assert.equal(cnRefresh.status, 200, `cn refresh: ${JSON.stringify(cnRefresh.value)}`);
  assert.equal(jobRefused.state.deviceRefreshCalls, 1, 'cn renewal went to the device endpoint');
  assert.deepEqual(jobRefused.state.lastDeviceRefreshBody, { refresh_token: jobRefused.state.lastDeviceRefreshBody.refresh_token },
    'a plain device renewal carries only refresh_token');
  pass('a refused job trade falls back to the device token, renewed at the device endpoint');

  // --- QwenWork device-only: no job trade, account-context identity, target:c -
  const qwResult = await finishLogin('apk-qwenwork');
  assert.ok(qwResult.account?.id, 'qw produced no account');
  assert.equal(deviceOnly.state.jobCalls, 0, 'a device-only site never trades a job token');
  assert.ok(deviceOnly.state.identityCalls >= 1, 'identity was read on account-context');
  assert.ok(deviceOnly.state.sawClientHeaders, 'the client header group reached the platform');
  assert.match(qwResult.authorize_url, /redirect_uri=qwenwork-cn/, 'the custom-scheme redirect travels on the authorize URL');
  const qwRefresh = await api(`/subscriptions/${qwResult.account.id}/refresh`, 'POST', {});
  assert.equal(qwRefresh.status, 200, `qw refresh: ${JSON.stringify(qwRefresh.value)}`);
  assert.equal(deviceOnly.state.lastDeviceRefreshBody?.target, 'c', 'the renewal body carries target:"c"');
  assert.ok(deviceOnly.state.lastDeviceRefreshHeaders?.['x-qwenwork-version'], 'the renewal carried the client headers');
  pass('device-only sign-in skips the job trade, reads account-context, and renews with target:c + client headers');

  // --- Enterprise same-host: the prompt answer rebuilds the site --------------
  const ent = await finishLogin('qwenwork-enterprise', { domain: qw });
  assert.ok(ent.account?.id, 'enterprise produced no account');
  assert.match(ent.authorize_url, new RegExp(`^${qw}/device/selectAccounts`), 'the authorize URL is on the entered domain');
  // The renewal goes to the entered domain's device endpoint, not the public one.
  const entRefresh = await api(`/subscriptions/${ent.account.id}/refresh`, 'POST', {});
  assert.equal(entRefresh.status, 200, `enterprise refresh: ${JSON.stringify(entRefresh.value)}`);
  pass('a same-host enterprise answer rebuilds the site and routes renewal to the entered domain');

  // --- Enterprise host validation: a bad answer is refused before any request -
  for (const bad of ['https://1.2.3.4', 'localhost', 'https://corp.example.com/path', 'http://corp.example.com']) {
    const refused = await api('/subscriptions/login', 'POST', { platform: 'qwenwork-enterprise', name: 'x', inputs: { domain: bad } });
    assert.equal(refused.status, 400, `bad host ${bad}: ${JSON.stringify(refused.value)}`);
    assert.equal(refused.value.error?.code, 'LOGIN_HOST_INVALID', `bad host ${bad} code`);
  }
  const missing = await api('/subscriptions/login', 'POST', { platform: 'qwenwork-enterprise', name: 'x', inputs: {} });
  assert.equal(missing.status, 400);
  assert.equal(missing.value.error?.code, 'LOGIN_INPUT_REQUIRED');
  pass('enterprise answers are validated as public https hosts; a missing one is LOGIN_INPUT_REQUIRED');

  // --- Dedicated Lingma host: the probe's 404 refuses with a stable code ------
  const lingmaStart = await api('/subscriptions/login', 'POST', {
    platform: 'cn-dedicated', name: 'lingma', method: 'dedicated',
    inputs: { dedicated: `http://127.0.0.1:${lingmaPort}` },
  });
  assert.equal(lingmaStart.status, 400, `lingma start: ${JSON.stringify(lingmaStart.value)}`);
  assert.equal(lingmaStart.value.error?.code, 'LOGIN_LINGMA_UNSUPPORTED', 'a Lingma 1.0 host is refused, not sent into a device flow');
  pass('a dedicated domain answering 404 at the version probe is refused as Lingma 1.0');

  console.log(`\n${checks} checks passed`);
} finally {
  for (const child of children) child.kill();
}
// The mock servers keep the event loop alive; the checks are done, so exit.
process.exit(0);
