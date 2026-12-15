// M0 acceptance against a real binary, temporary Vault and isolated HTTP mock.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { once } from 'node:events';
import { mkdtemp, rm } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';

assert.ok(process.argv[2], 'Pass the freshly built gatewayd executable');
const exe = resolve(process.argv[2]);
const dir = await mkdtemp(join(tmpdir(), 'gateway-model-check-'));
const adminToken = randomBytes(32).toString('hex');
const upstreamKey = randomBytes(32).toString('hex');
const privateText = randomBytes(32).toString('hex');
const models = ['m0-answers', 'm0-refused', 'group/m0-empty'];
const upstream = [];
let child;
let exit;
let base;
let stderr = '';
let checks = 0;
let pauseCatalogue;
const pass = name => { checks++; console.log(`PASS ${name}`); };
const browser = process.argv[3] === '--browser';
let browserTokenServed = false;
let closeBrowser;
const browserDone = new Promise(resolve => { closeBrowser = resolve; });

const mock = createServer(async (req, res) => {
  try {
    // A disposable browser bridge serves only the generated fixture token and
    // only to the exact origin of this script's gateway. No production auth
    // settings change; the browser still logs in to the real gateway.
    if (browser && base && !browserTokenServed && req.url === '/fixture-admin' && req.method === 'GET' && req.headers.origin === base) {
      browserTokenServed = true;
      return res.writeHead(200, { 'access-control-allow-origin': base, 'cache-control': 'no-store' }).end(adminToken);
    }
    if (browser && req.url === '/fixture-done' && req.method === 'POST' && req.headers.origin === base) {
      res.writeHead(204, { 'access-control-allow-origin': base }).end();
      closeBrowser();
      return;
    }
    const bearer = req.headers.authorization === `Bearer ${upstreamKey}`;
    if (req.method === 'GET' && req.url === '/v1/models') {
      upstream.push({ kind: 'catalogue', valid: bearer });
      const paused = pauseCatalogue;
      if (paused) {
        pauseCatalogue = undefined;
        paused.arrived();
        await paused.released;
      }
      return res.writeHead(bearer ? 200 : 401, { 'content-type': 'application/json' })
        .end(JSON.stringify({ data: (paused ? ['late-catalogue-model'] : models).map(id => ({ id })) }));
    }
    let raw = '';
    for await (const chunk of req) raw += chunk;
    const body = JSON.parse(raw);
    const valid = bearer && req.method === 'POST' && req.url === '/v1/chat/completions'
      && models.includes(body.model) && body.stream === false && body.max_tokens === 32
      && body.messages?.length === 1 && body.messages[0].role === 'user'
      && body.messages[0].content === 'Reply with OK.';
    upstream.push({ kind: body.model, valid });
    if (!valid || body.model === models[1]) return res.writeHead(valid ? 403 : 400, { 'content-type': 'application/json' })
      .end(JSON.stringify({ error: { message: privateText } }));
    res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({
      object: 'chat.completion',
      choices: [{ index: 0, message: { role: 'assistant', content: body.model === models[2] ? '  ' : privateText }, finish_reason: 'stop' }],
    }));
  } catch {
    upstream.push({ kind: 'invalid', valid: false });
    res.writeHead(400).end();
  }
});

try {
  mock.listen(0, '127.0.0.1');
  await once(mock, 'listening');
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^GATEWAY_/i.test(key)));
  child = spawn(exe, ['--host', '127.0.0.1', '--port', '0', '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key')], {
    cwd: dir, env: { ...env, GATEWAY_ADMIN_TOKEN: adminToken }, stdio: ['ignore', 'pipe', 'pipe'],
  });
  exit = once(child, 'close').catch(() => []);
  const stdout = createInterface({ input: child.stdout });
  createInterface({ input: child.stderr }).on('line', line => { stderr += line + '\n'; });
  base = await new Promise((resolve, reject) => {
    const done = (fn, value) => { clearTimeout(timer); fn(value); };
    const timer = setTimeout(() => done(reject, new Error('fixture gateway startup timed out')), 15000);
    stdout.on('line', line => {
      const match = line.match(/preview (http:\/\/127\.0\.0\.1:\d+)\/app\/$/);
      if (match) done(resolve, match[1]);
    });
    child.once('error', error => done(reject, error));
    child.once('close', code => done(reject, new Error(`fixture gateway exited: ${code}`)));
  });
  async function api(path, status, { method = 'GET', body, headers = { 'x-gateway-admin': adminToken } } = {}) {
    const url = new URL(`/api/v1${path}`, base);
    assert.equal(url.origin, base);
    const response = await fetch(url, { method, headers: { 'content-type': 'application/json', ...headers }, body: JSON.stringify(body), redirect: 'error', signal: AbortSignal.timeout(35000) });
    assert.equal(response.status, status, `${method} ${path}`);
    const raw = await response.text();
    assert.ok(!raw.includes(privateText) && !raw.includes(upstreamKey) && !raw.includes(adminToken), 'fixture data leaked to management response');
    return raw ? JSON.parse(raw) : null;
  }
  const conn = await api('/provider-connections', 201, { method: 'POST', body: {
    provider_id: 'm0-fixture', display_name: 'M0 fixture', implementation_kind: 'first_party', implementation_id: 'openai-compatible',
    base_url: `http://127.0.0.1:${mock.address().port}/v1`, allow_private: true, auth_kind: 'api_key', secret: upstreamKey,
    capabilities: ['chat', 'models'], enabled: true,
  } });
  const other = await api('/provider-connections', 201, { method: 'POST', body: {
    provider_id: 'm0-other', display_name: 'M0 sibling', implementation_kind: 'first_party', implementation_id: 'openai-compatible',
    base_url: `http://127.0.0.1:${mock.address().port}/unused`, allow_private: true, auth_kind: 'none', models,
    capabilities: ['chat', 'models'], enabled: true,
  } });
  const prefix = `/provider-connections/${conn.id}`;
  const check = (model, status = 200, options = {}) => api(`${prefix}/model-check`, status, { method: 'POST', body: { model }, ...options });
  assert.deepEqual(await api(`${prefix}/models`, 200), []);
  const synced = await api(`${prefix}/sync`, 200, { method: 'POST', body: {} });
  assert.deepEqual(synced.map(row => row.model).sort(), [...models].sort());
  const catalogue = await api(`${prefix}/models`, 200);
  assert.deepEqual(upstream, [{ kind: 'catalogue', valid: true }]);
  pass('synced catalogue lists all three models without calling any of them');

  const key = await api('/keys', 201, { method: 'POST', body: { label: 'M0 fixture' } });
  await check(models[0], 401, { headers: {} });
  await check(models[0], 401, { headers: { authorization: `Bearer ${key.token}` } });
  await check(models[0], 400, { body: { model: models[0], prompt: 'not allowed' } });
  const missing = await check('missing-model', 404);
  assert.equal(missing.error.code, 'MODEL_NOT_FOUND');
  await api(`/provider-connections/${other.id}`, 200, { method: 'PATCH', body: { enabled: false } });
  const disabled = await api(`/provider-connections/${other.id}/model-check`, 404, {
    method: 'POST', body: { model: models[0] },
  });
  assert.equal(disabled.error.code, 'CONNECTION_DISABLED');
  await api(`/provider-connections/${other.id}`, 200, { method: 'PATCH', body: { enabled: true, capabilities: ['models'] } });
  const denied = await api(`/provider-connections/${other.id}/model-check`, 403, {
    method: 'POST', body: { model: models[0] },
  });
  assert.equal(denied.error.code, 'CAPABILITY_NOT_APPROVED');
  assert.equal(upstream.length, 1);
  pass('unauthorized, malformed, missing, disabled and unapproved checks never reach upstream');

  const before = await api(prefix, 200);
  const beforeOther = await api(`/provider-connections/${other.id}`, 200);
  const good = await check(models[0]);
  const bad = await check(models[1]);
  const blank = await check(models[2]);
  assert.deepEqual([good.outcome, bad.outcome, blank.outcome], ['available', 'failed', 'inconclusive']);
  assert.deepEqual([good.code, bad.code, blank.code], [null, 'upstream_forbidden', 'MODEL_CHECK_NO_TEXT']);
  for (const [i, result] of [good, bad, blank].entries()) {
    assert.equal(result.model, models[i]);
    assert.ok(result.request_id && Number.isInteger(result.duration_ms) && result.duration_ms >= 0);
  }
  assert.deepEqual(upstream.slice(1), models.map(kind => ({ kind, valid: true })));
  pass('the three listed models yield distinct verdicts using the exact configured connection');

  const records = await api('/requests', 200);
  for (const result of [good, bad, blank]) {
    const row = records.find(row => row.id === result.request_id);
    assert.ok(row && row.source_id === conn.id && row.model === result.model && row.key_id === null && row.purpose === 'model_check');
    const attempts = await api(`/requests/${result.request_id}/attempts`, 200);
    assert.equal(attempts.length, 1);
    assert.equal(attempts[0].source_id, conn.id);
  }
  assert.deepEqual(await api(prefix, 200), before);
  assert.deepEqual(await api(`/provider-connections/${other.id}`, 200), beforeOther);
  assert.deepEqual(await api(`${prefix}/models`, 200), catalogue);
  pass('request and attempt IDs correlate; neither connection health nor catalogue is overwritten');

  if (!browser) {
    let arrived;
    let release;
    const reachedUpstream = new Promise(resolve => { arrived = resolve; });
    pauseCatalogue = { arrived, released: new Promise(resolve => { release = resolve; }) };
    const pending = api(`${prefix}/sync`, 409, { method: 'POST', body: {} });
    // If sync fails before reaching the mock, surface its assertion instead of
    // waiting forever. Always release the mock if the concurrent edit fails.
    try {
      await Promise.race([reachedUpstream, pending.then(() => { throw new Error('sync returned before the fixture request arrived'); })]);
      await api(prefix, 200, { method: 'PATCH', body: { enabled: false } });
    } finally {
      release();
    }
    assert.equal((await pending).error.code, 'CONNECTION_CATALOGUE_STALE');
    assert.deepEqual(await api(`${prefix}/models`, 200), catalogue);
    assert.equal((await api(prefix, 200)).status, 'disabled');
    pass('a late sync cannot publish against a changed connection');
  }

  if (browser) {
    console.log(`BROWSER ${base}/app/ FIXTURE http://127.0.0.1:${mock.address().port}`);
    await Promise.race([browserDone, exit, new Promise(resolve => {
      const timeout = setTimeout(resolve, 12 * 60 * 1000);
      timeout.unref();
    })]);
  }
  child.kill();
  await exit;
  for (const sensitive of [adminToken, key.token, upstreamKey, privateText]) assert.ok(!stderr.includes(sensitive));
  pass('the fixture credential and upstream text did not enter stderr');
  console.log(`RESULT ${checks} model check assertions passed`);
} finally {
  if (child?.pid && child.exitCode === null && child.signalCode === null) child.kill();
  if (exit) await exit;
  if (mock.listening) await new Promise((done, reject) => mock.close(err => err ? reject(err) : done()));
  await rm(dir, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 });
}
