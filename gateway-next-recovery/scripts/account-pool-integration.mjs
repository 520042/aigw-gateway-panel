// Account failover over the admin API, against a real gatewayd binary. One
// connection pins one account; an ordered group of connections provides the
// rotation the retired per-source account pool used to.
//
// The unit tests in `crates/gateway-control/tests/account_pool.rs` drive the
// router directly; this suite proves the same behaviour survives the HTTP
// surface and a restart, which is what an operator actually depends on.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-pool-'));
const adminToken = randomBytes(32).toString('hex');
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

/** Tokens the mock upstream saw, in order. */
const seen = [];
/** Statuses to answer with, consumed in order. */
let script = [];
const upstream = createServer((req, res) => {
  const token = String(req.headers.authorization ?? '').replace(/^Bearer /, '');
  seen.push(token);
  const status = script.length ? script.shift() : 200;
  if (status === 200) {
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({
      id: 'chatcmpl-1', object: 'chat.completion', created: 1, model: 'model-a',
      choices: [{ index: 0, finish_reason: 'stop', message: { role: 'assistant', content: 'ok' } }],
    }));
  }
  res.statusCode = status;
  res.setHeader('content-type', 'application/json');
  res.end(JSON.stringify({ error: { message: 'upstream said no' } }));
});
const listen = server => new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server.address().port)));

try {
  const upstreamPort = await listen(upstream);
  const reserve = createServer();
  const port = await listen(reserve);
  await new Promise(resolve => reserve.close(resolve));
  const base = `http://127.0.0.1:${port}`;
  const start = () => spawn(exe, [
    '--port', String(port), '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key'),
  ], { env: { ...process.env, GATEWAY_ADMIN_TOKEN: adminToken }, stdio: ['ignore', 'pipe', 'pipe'] });
  const ready = async child => {
    for (let i = 0; i < 200; i++) {
      if (child.exitCode !== null) throw new Error('gateway exited');
      try { if ((await fetch(base + '/healthz')).ok) return; } catch { /* wait */ }
      await new Promise(r => setTimeout(r, 80));
    }
    throw new Error('gateway did not become ready');
  };
  let child = start();
  children.add(child);
  await ready(child);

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

  // Two static-token accounts, so the test controls which token is which.
  const tokens = {};
  const accounts = [];
  for (const name of ['first', 'second']) {
    const token = `tok-${name}-${randomBytes(4).toString('hex')}`;
    tokens[name] = token;
    const account = await api('/subscriptions', 'POST', {
      platform: 'static_token', name,
      credential: { kind: 'static_token', token },
    });
    assert.equal(account.status, 201, JSON.stringify(account.value));
    accounts.push(account.value);
  }

  // One connection per account: a connection pins one credential.
  const connect = async (name, account) => {
    const created = await api('/provider-connections', 'POST', {
      implementation_kind: 'first_party', capabilities: ['chat', 'stream', 'models'],
      display_name: `pooled ${name}`, provider_id: 'local-fixture', implementation_id: 'openai-compatible',
      base_url: `http://127.0.0.1:${upstreamPort}/v1`, auth_kind: 'static_token',
      credential_ref: account.id, enabled: true, allow_private: true, models: ['model-a'],
    });
    assert.equal(created.status, 201, JSON.stringify(created.value));
    return created.value;
  };
  const first = await connect('first', accounts[0]);
  const second = await connect('second', accounts[1]);

  // Both members serve model-a, so they are selected through an ordered group.
  const group = await api('/groups', 'PUT', {
    name: 'pool',
    members: [
      { source_id: first.id, model: 'model-a' },
      { source_id: second.id, model: 'model-a' },
    ],
  });
  assert.equal(group.status, 201, JSON.stringify(group.value));

  const key = await api('/keys', 'POST', { label: 'pool' });
  assert.equal(key.status, 201);

  const chat = async () => {
    const response = await fetch(base + '/v1/chat/completions', {
      method: 'POST',
      headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
      body: JSON.stringify({ model: 'pool', messages: [{ role: 'user', content: 'hi' }] }),
    });
    return { status: response.status, value: await response.json() };
  };

  // 1. The first attempt uses the member in position 0.
  script = [200];
  assert.equal((await chat()).status, 200);
  assert.equal(seen.length, 1);
  assert.equal(seen[0], tokens.first);
  pass('the first attempt uses the first group member');

  // 2. A rate-limited first account rotates to the second within one call.
  const before = seen.length;
  script = [429, 200];
  const rotated = await chat();
  assert.equal(rotated.status, 200, JSON.stringify(rotated.value));
  assert.equal(seen.length - before, 2, 'the retry must reach the upstream on the second account');
  assert.equal(seen[before], tokens.first);
  assert.equal(seen[before + 1], tokens.second, 'the two attempts must carry different credentials');
  pass('a rate-limited account rotates to the next one within one call');

  // 3. The cooled account is skipped by the next request.
  const afterRotation = seen.length;
  script = [200];
  assert.equal((await chat()).status, 200);
  assert.equal(seen.length - afterRotation, 1, 'no wasted attempt on a cooling account');
  assert.equal(seen.at(-1), tokens.second);
  pass('a cooling account is skipped by the next request');

  // 4. A restart keeps the group and still routes through the cooled member.
  child.kill();
  await new Promise(resolve => child.once('exit', resolve));
  children.delete(child);
  child = start();
  children.add(child);
  await ready(child);
  script = [200];
  assert.equal((await chat()).status, 200);
  assert.equal(seen.at(-1), tokens.second, 'the last-good member keeps serving after a restart');
  pass('the failover group survives a restart');

  console.log(`RESULT ${checks} account failover checks passed`);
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
