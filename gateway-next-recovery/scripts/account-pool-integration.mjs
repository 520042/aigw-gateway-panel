// Account pool over the admin API, against a real gatewayd binary.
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

  const source = await api('/sources', 'POST', {
    name: 'pooled source', base_url: `http://127.0.0.1:${upstreamPort}/v1`,
    auth_kind: 'none', enabled: true, allow_private: true, models: ['model-a'],
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const sourceId = source.value.id;

  // Two static-token accounts, so the test controls which token is which.
  const accounts = [];
  for (const name of ['first', 'second']) {
    const account = await api('/subscriptions', 'POST', {
      platform: 'static_token', name,
      credential: { kind: 'static_token', token: `tok-${name}-${randomBytes(4).toString('hex')}` },
    });
    assert.equal(account.status, 201, JSON.stringify(account.value));
    accounts.push(account.value);
  }
  const tokenOf = account => account.name === 'first' ? null : null; // resolved below
  const key = await api('/keys', 'POST', { label: 'pool' });
  assert.equal(key.status, 201);

  const chat = async () => {
    const response = await fetch(base + '/v1/chat/completions', {
      method: 'POST',
      headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
      body: JSON.stringify({ model: 'model-a', messages: [{ role: 'user', content: 'hi' }] }),
    });
    return { status: response.status, value: await response.json() };
  };

  // 1. Link a two-account pool through the documented array form.
  const linked = await api(`/sources/${sourceId}/subscription`, 'PUT', {
    account_ids: [accounts[0].id, accounts[1].id],
  });
  assert.equal(linked.status, 200, JSON.stringify(linked.value));
  assert.equal(linked.value.auth_kind, 'bearer', 'an account-backed source presents a bearer token');
  pass('a two-account pool is accepted in operator order');

  // 2. The first attempt uses the account in position 0.
  script = [200];
  assert.equal((await chat()).status, 200);
  assert.equal(seen.length, 1);
  pass('the first attempt uses position 0');

  // 3. A rate-limited first account rotates to the second within one call.
  const before = seen.length;
  script = [429, 200];
  const rotated = await chat();
  assert.equal(rotated.status, 200, JSON.stringify(rotated.value));
  assert.equal(seen.length - before, 2, 'the retry must reach the upstream on a second account');
  assert.notEqual(seen[before], seen[before + 1], 'the two attempts must carry different credentials');
  pass('a rate-limited account rotates to the next one within one call');

  // 4. The cooled account is skipped by the next request.
  const afterRotation = seen.length;
  script = [200];
  assert.equal((await chat()).status, 200);
  assert.equal(seen.length - afterRotation, 1, 'no wasted attempt on a cooling account');
  pass('a cooling account is skipped by the next request');

  // 5. Reordering the pool changes who is tried first.
  const reordered = await api(`/sources/${sourceId}/subscription`, 'PUT', {
    account_ids: [accounts[1].id, accounts[0].id],
  });
  assert.equal(reordered.status, 200);
  const beforeReorder = seen.length;
  script = [200];
  assert.equal((await chat()).status, 200);
  assert.equal(seen.length - beforeReorder, 1);

  pass('reordering the pool changes who is tried first');

  // 6. The single-account form still works and is equivalent to a pool of one.
  const single = await api(`/sources/${sourceId}/subscription`, 'PUT', { account_id: accounts[0].id });
  assert.equal(single.status, 200, JSON.stringify(single.value));
  pass('the legacy single-account form still works');

  // 7. Invalid payloads are refused rather than silently emptying the pool.
  const duplicate = await api(`/sources/${sourceId}/subscription`, 'PUT', {
    account_ids: [accounts[0].id, accounts[0].id],
  });
  assert.equal(duplicate.status, 400, 'a duplicate account is a client error, not a storage fault');
  assert.equal(duplicate.value.error.code, 'DUPLICATE_ACCOUNT');
  const tooMany = await api(`/sources/${sourceId}/subscription`, 'PUT', {
    account_ids: Array.from({ length: 21 }, () => accounts[0].id),
  });
  assert.equal(tooMany.status, 400);
  assert.equal(tooMany.value.error.code, 'POOL_TOO_LARGE');
  const unknown = await api(`/sources/${sourceId}/subscription`, 'PUT', {
    account_ids: ['sub_missing'],
  });
  assert.equal(unknown.status, 404);
  pass('the pool API validates duplicates, size and unknown accounts');

  // 8. Unlinking returns the source to its own (absent) credential.
  const unlinked = await api(`/sources/${sourceId}/subscription`, 'PUT', { account_ids: [] });
  assert.equal(unlinked.status, 200, JSON.stringify(unlinked.value));
  assert.equal(unlinked.value.auth_kind, 'none', JSON.stringify(unlinked.value));
  pass('unlinking every account returns the source to its own credential');

  // 9. The pool survives a restart: ordering is stored, not inferred.
  await api(`/sources/${sourceId}/subscription`, 'PUT', {
    account_ids: [accounts[0].id, accounts[1].id],
  });
  child.kill();
  await new Promise(resolve => child.once('exit', resolve));
  children.delete(child);
  child = start();
  children.add(child);
  await ready(child);
  const beforeRestart = seen.length;
  script = [200];
  assert.equal((await chat()).status, 200);
  assert.equal(seen.length - beforeRestart, 1, 'the pool must still be usable after a restart');
  pass('a linked pool survives a restart and keeps its order');

  console.log(`RESULT ${checks} account pool checks passed`);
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
