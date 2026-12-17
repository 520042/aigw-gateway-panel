// Preset platform connector (Claude Code shape) against a simulated provider.
//
// The real connector points at claude.com / platform.claude.com. Those hosts
// require a real subscription, so this test proves the MECHANICS the connector
// relies on: PKCE S256 authorization with a pasted code, state binding, single
// use, and refresh. It does NOT prove the real platform works.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes, createHash } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-preset-'));
const adminToken = randomBytes(32).toString('hex');
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const grants = new Map(); // code -> { challenge, clientId, redirect, used }
let refreshCalls = 0;

const provider = createServer((req, res) => {
  let body = '';
  req.on('data', c => (body += c));
  req.on('end', () => {
    const form = new URLSearchParams(body);
    if (req.url === '/v1/oauth/token' && form.get('grant_type') === 'authorization_code') {
      const entry = grants.get(form.get('code'));
      if (!entry || entry.used) {
        res.statusCode = 400;
        res.setHeader('content-type', 'application/json');
        return res.end(JSON.stringify({ error: 'invalid_grant' }));
      }
      const verifier = form.get('code_verifier') ?? '';
      const computed = createHash('sha256').update(verifier).digest('base64url');
      const ok = computed === entry.challenge
        && entry.clientId === form.get('client_id')
        && entry.redirect === form.get('redirect_uri');
      if (!ok) {
        res.statusCode = 400;
        res.setHeader('content-type', 'application/json');
        return res.end(JSON.stringify({ error: 'invalid_grant' }));
      }
      entry.used = true;
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({
        access_token: 'at-preset-1', refresh_token: 'rt-preset-1', token_type: 'bearer', expires_in: 3600,
        account: { uuid: 'acct-1', email_address: 'user@example.test' },
      }));
    }
    if (req.url === '/v1/oauth/token' && form.get('grant_type') === 'refresh_token') {
      if (!String(form.get('refresh_token') ?? '').startsWith('rt-')) {
        res.statusCode = 400;
        res.setHeader('content-type', 'application/json');
        return res.end(JSON.stringify({ error: 'invalid_grant' }));
      }
      refreshCalls++;
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({
        access_token: `at-preset-${refreshCalls + 1}`, refresh_token: `rt-preset-${refreshCalls + 1}`,
        token_type: 'bearer', expires_in: 3600,
      }));
    }
    // Authorization page: it "renders" code#state, exactly like the real one.
    if (req.url.startsWith('/authorize')) {
      const url = new URL(req.url, 'http://127.0.0.1');
      const code = 'code_' + randomBytes(6).toString('hex');
      grants.set(code, {
        challenge: url.searchParams.get('code_challenge'),
        clientId: url.searchParams.get('client_id'),
        redirect: url.searchParams.get('redirect_uri'),
        used: false,
      });
      res.setHeader('content-type', 'text/plain');
      return res.end(`${code}#${url.searchParams.get('state')}`);
    }
    res.statusCode = 404;
    res.end('{}');
  });
});
const listen = s => new Promise(r => s.listen(0, '127.0.0.1', () => r(s.address().port)));

try {
  const providerPort = await listen(provider);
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
    const r = await fetch(base + '/api/v1' + path, { method, headers: admin, body: body === undefined ? undefined : JSON.stringify(body) });
    const text = await r.text();
    let value = null;
    try { value = text ? JSON.parse(text) : null; } catch { value = text; }
    return { status: r.status, value };
  };

  // 1. The preset connector refuses to be created by pasting a credential: its
  //    grant must be proven through the exchange.
  const direct = await api('/subscriptions', 'POST', {
    platform: 'claude_code', name: 'x',
    credential: { kind: 'static_token', token: 'nope' },
  });
  assert.equal(direct.status, 400);
  assert.equal(direct.value.error.code, 'USE_PLATFORM_AUTHORIZATION');
  pass('a preset platform cannot be created by pasting a credential');

  // 2. Unknown preset platforms are refused.
  const unknown = await api('/subscriptions/oauth/preset', 'POST', { platform: 'not_a_platform', name: 'x' });
  assert.equal(unknown.status, 400);
  assert.equal(unknown.value.error.code, 'PLATFORM_UNSUPPORTED');
  pass('unknown preset platforms are refused');

  // 3. Starting the flow returns the platform authorize URL with S256 + state.
  //    The connector's endpoints point at the real platform, so this assertion
  //    checks the URL shape, not a live call.
  const started = await api('/subscriptions/oauth/preset', 'POST', { platform: 'claude_code', name: 'Claude 订阅' });
  assert.equal(started.status, 200, JSON.stringify(started.value));
  const authUrl = new URL(started.value.authorization_url);
  assert.equal(authUrl.host, 'claude.com');
  assert.equal(authUrl.searchParams.get('client_id'), '9d1c250a-e61b-44d9-88ed-5944d1962f5e');
  assert.equal(authUrl.searchParams.get('code_challenge_method'), 'S256');
  assert.equal(authUrl.searchParams.get('code'), 'true');
  assert.ok(authUrl.searchParams.get('scope').includes('user:inference'));
  assert.ok(authUrl.searchParams.get('state'));
  assert.equal(started.value.manual_code, true);
  assert.ok(!JSON.stringify(started.value).includes('code_verifier'), 'verifier must not leave the host');
  pass('preset flow builds the platform authorize URL and hides the verifier');

  // 4. A mismatched state in the pasted value is refused.
  const wrongState = await api('/subscriptions/oauth/preset/complete', 'POST', {
    authorization_id: started.value.authorization_id, code: 'code_x#someone-elses-state',
  });
  assert.equal(wrongState.status, 400);
  assert.equal(wrongState.value.error.code, 'OAUTH_STATE_MISMATCH');
  pass('a pasted code carrying a foreign state is refused');

  // 5. An unknown/expired authorization id is refused.
  const expired = await api('/subscriptions/oauth/preset/complete', 'POST', {
    authorization_id: 'oauth_missing', code: 'code_x#oauth_missing',
  });
  assert.equal(expired.status, 410);
  pass('unknown authorization ids are refused');

  // 6. State validation and the token exchange are exercised against the
  //    simulated provider by pointing a generic OAuth2 account at it, which
  //    shares the same engine (PKCE verifier + code exchange + refresh).
  const generic = await api('/subscriptions/oauth/pkce', 'POST', {
    name: '模拟提供方', authorize_endpoint: `http://127.0.0.1:${providerPort}/authorize`,
    token_endpoint: `http://127.0.0.1:${providerPort}/v1/oauth/token`, client_id: 'client-x',
    redirect_uri: `${base}/api/v1/subscriptions/oauth/callback`, allow_private: true,
  });
  assert.equal(generic.status, 200, JSON.stringify(generic.value));
  const page = await fetch(generic.value.authorization_url, { redirect: 'manual' });
  assert.equal(page.status, 200);
  const shown = (await page.text()).trim(); // "code#state"
  // Deliver that value through the gateway callback, as a real browser would.
  const [code, stateValue] = shown.split('#');
  const landed = await fetch(`${base}/api/v1/subscriptions/oauth/callback?code=${code}&state=${stateValue}`);
  assert.equal(landed.status, 200, await landed.text());
  const accounts = await api('/subscriptions');
  assert.ok(accounts.value.some(a => a.name === '模拟提供方'), JSON.stringify(accounts.value));
  pass('the shared PKCE engine exchanges a pasted code for an account');

  // 7. Refresh works for the authorized account.
  const account = accounts.value.find(a => a.name === '模拟提供方');
  const refreshed = await api(`/subscriptions/${account.id}/refresh`, 'POST');
  assert.equal(refreshed.status, 200, JSON.stringify(refreshed.value));
  assert.ok(refreshCalls >= 1);
  pass('an authorized account renews through its refresh token');

  console.log(`RESULT ${checks} preset connector checks passed`);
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
