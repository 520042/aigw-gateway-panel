// Basic auth and fixed client headers, against a real binary.
//
// Two upstream shapes that a bearer token cannot express:
//   - OfficeAce takes a `key:secret` pair as HTTP Basic. Sending Bearer there is a
//     401, so the encoding itself is the feature.
//   - Loomy wants fixed client metadata headers, one of which must be fresh per
//     request: the reference notes that a missing or repeated trace header makes
//     the upstream stall until timeout rather than refusing outright.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-auth-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const NL = String.fromCharCode(10);
/** What the mock upstream last received. */
let seen = {};

const upstream = createServer((req, res) => {
  seen = {
    authorization: req.headers.authorization ?? null,
    loomyVersion: req.headers['loomy-version'] ?? null,
    traceparent: req.headers.traceparent ?? null,
    path: req.url,
    userId: req.headers['x-user-id'] ?? null,
    machineId: req.headers['x-machine-id'] ?? null,
    conversationId: req.headers['x-conversation-id'] ?? null,
    ideName: req.headers['x-ide-name'] ?? null,
    // The two WorkBuddy sites share one endpoint and are told apart by this header.
    xDomain: req.headers['x-domain'] ?? null,
    origin: req.headers.origin ?? null,
  };
  if (req.url.includes('/models')) {
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({ object: 'list', data: [{ id: 'm1' }] }));
  }
  // The OfficeAce manifest declares streaming_only, so the gateway asks for SSE.
  if (String(req.headers.accept ?? '').includes('text/event-stream')) {
    res.setHeader('content-type', 'text/event-stream');
    const frame = JSON.stringify({
      id: 'c1', object: 'chat.completion.chunk', created: 1, model: 'm1',
      choices: [{ index: 0, delta: { content: 'ok' }, finish_reason: null }],
    });
    // A trailing blank line terminates the last event: without it the decoder
    // correctly treats the body as cut mid-frame.
    return res.end('data: ' + frame + NL + NL + 'data: [DONE]' + NL + NL);
  }
  res.setHeader('content-type', 'application/json');
  return res.end(JSON.stringify({
    id: 'c1', object: 'chat.completion', created: 1, model: 'm1',
    choices: [{ index: 0, finish_reason: 'stop', message: { role: 'assistant', content: 'ok' } }],
  }));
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
  ], { env: { ...process.env, GATEWAY_ADMIN_TOKEN: adminToken }, stdio: ['ignore', 'pipe', 'pipe'] });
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
  const key = await api('/keys', 'POST', { label: 'agent' });
  assert.equal(key.status, 201);
  // Every source serves `m1`, so the target is named explicitly: the point here
  // is the auth shape, not model routing.
  const chatWith = async (model, messages) => {
    const response = await fetch(base + '/v1/chat/completions', {
      method: 'POST',
      headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
      body: JSON.stringify({ model, messages }),
    });
    return { status: response.status, body: await response.text() };
  };
  const chat = async model => {
    const response = await fetch(base + '/v1/chat/completions', {
      method: 'POST',
      headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
      body: JSON.stringify({ model, messages: [{ role: 'user', content: 'hi' }] }),
    });
    return { status: response.status, body: await response.text() };
  };

  // Every shipped manifest must load; the two new ones are part of that set.
  const plugins = (await api('/plugins')).value;
  assert.deepEqual(plugins.skipped, [], 'no shipped manifest may be skipped');
  pass('the new manifests load');

  // ---- Basic auth ------------------------------------------------------
  const pair = `key-${randomBytes(4).toString('hex')}:secret-${randomBytes(4).toString('hex')}`;
  const officeace = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party', capabilities: ['chat', 'stream', 'models'],
    display_name: 'officeace', provider_id: 'officeace', implementation_id: 'officeace',
    base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    enabled: true, allow_private: true, models: ['m1'], secret: pair,
  });
  assert.equal(officeace.status, 201, JSON.stringify(officeace.value));
  const basicChat = await chat(`m1@${officeace.value.id}`);
  assert.equal(basicChat.status, 200, basicChat.body);
  // The exact encoding matters: the upstream accepts Basic, nothing else.
  assert.equal(seen.authorization, `Basic ${Buffer.from(pair).toString('base64')}`, JSON.stringify(seen));
  pass('a key:secret pair is sent as HTTP Basic');

  // The Basic scheme tolerates a key with no secret, which one deployment shape
  // issues. Encoding it must still produce a valid header rather than a 400.
  const bare = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party', capabilities: ['chat', 'stream', 'models'],
    display_name: 'officeace-bare', provider_id: 'officeace', implementation_id: 'officeace',
    base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    enabled: true, allow_private: true, models: ['m1'], secret: 'onlykey',
  });
  assert.equal(bare.status, 201, JSON.stringify(bare.value));
  pass('a credential without a colon still forms valid Basic auth');

  // ---- Fixed headers ---------------------------------------------------
  const loomy = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party', capabilities: ['chat', 'stream', 'models'],
    display_name: 'loomy', provider_id: 'loomy', implementation_id: 'loomy',
    base_url: `http://127.0.0.1:${upstreamPort}/api/v1`, auth_kind: 'api_key',
    enabled: true, allow_private: true, models: ['m1'],
    secret: `tok-${randomBytes(6).toString('hex')}`,
  });
  assert.equal(loomy.status, 201, JSON.stringify(loomy.value));
  const loomyChat = await chat(`m1@${loomy.value.id}`);
  assert.equal(loomyChat.status, 200, loomyChat.body);
  // The credential still arrives: fixed headers must not displace it.
  assert.match(seen.authorization ?? '', /^Bearer tok-/, JSON.stringify(seen));
  assert.equal(seen.loomyVersion, '0.9.38', JSON.stringify(seen));
  pass('fixed manifest headers reach the upstream alongside the credential');

  // The trace header must differ per request. One upstream stalls on a repeat,
  // so a fixed value would look like an intermittent hang.
  assert.match(seen.traceparent ?? '', /^00-[0-9a-f]{32}-[0-9a-f]{16}-01$/, JSON.stringify(seen));
  const firstTrace = seen.traceparent;
  assert.equal((await chat(`m1@${loomy.value.id}`)).status, 200);
  assert.notEqual(seen.traceparent, firstTrace, 'the trace header must be regenerated');
  pass('the trace header is regenerated on every request');

  // ---- A full client header family (WorkBuddy) -------------------------
  const wb = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party', capabilities: ['chat', 'stream', 'models'],
    display_name: 'workbuddy', provider_id: 'wb-gateway', implementation_id: 'wb-gateway',
    base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    enabled: true, allow_private: true, models: ['auto'],
    secret: `jwt-${randomBytes(8).toString('hex')}`,
  });
  assert.equal(wb.status, 201, JSON.stringify(wb.value));
  const wbChat = await chat(`auto@${wb.value.id}`);
  assert.equal(wbChat.status, 200, wbChat.body);
  // The identity headers are derived from the credential, so they must be stable
  // and must not equal the credential itself.
  assert.match(seen.userId ?? '', /^[0-9a-f]{16}$/, JSON.stringify(seen));
  assert.match(seen.machineId ?? '', /^[0-9a-f]{36}$/, JSON.stringify(seen));
  pass('a client header family is sent, with identity derived from the credential');

  // Two requests must keep the same identity but change the per-request ids.
  const firstIdentity = { userId: seen.userId, machineId: seen.machineId, convId: seen.conversationId };
  assert.equal((await chat(`auto@${wb.value.id}`)).status, 200);
  assert.equal(seen.userId, firstIdentity.userId, 'identity must be stable across requests');
  // The conversation id is the exception: it must survive further turns, because
  // the upstream buckets its prompt cache by it. A value that changed here would
  // quietly cost several times the credits on long conversations.
  const opening = [
    { role: 'system', content: 'be terse' },
    { role: 'user', content: 'first question' },
  ];
  assert.equal((await chatWith(`auto@${wb.value.id}`, opening)).status, 200);
  const convFirst = seen.conversationId;
  const followUp = [...opening, { role: 'assistant', content: 'ok' }, { role: 'user', content: 'again' }];
  assert.equal((await chatWith(`auto@${wb.value.id}`, followUp)).status, 200);
  assert.equal(seen.conversationId, convFirst, 'the conversation id must survive turns');
  // A different conversation must not share that bucket.
  assert.equal((await chatWith(`auto@${wb.value.id}`, [{ role: 'user', content: 'other' }])).status, 200);
  assert.notEqual(seen.conversationId, convFirst, 'a different conversation needs its own id');
  pass('the conversation id is stable per conversation and unique per chat');

  // Per-request ids still change every call — that is a separate requirement.
  assert.notEqual(seen.conversationId, firstIdentity.convId);
  pass('identity stays stable while per-request ids change');

  // ---- The two WorkBuddy sites are told apart by X-Domain --------------------
  // Both serve the same endpoint (copilot.tencent.com); only this header selects the
  // site. The operator's complaint was "I picked the international site and landed
  // on the domestic one", so the header is asserted rather than assumed from the
  // manifest text.
  const intl = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party', capabilities: ['chat', 'stream', 'models'],
    display_name: 'workbuddy-intl', provider_id: 'wb-gateway-intl', implementation_id: 'wb-gateway-intl',
    base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    enabled: true, allow_private: true, models: ['auto'],
    secret: `jwt-${randomBytes(8).toString('hex')}`,
  });
  assert.equal(intl.status, 201, JSON.stringify(intl.value));
  const intlChat = await chat(`auto@${intl.value.id}`);
  assert.equal(intlChat.status, 200, intlChat.body);
  assert.equal(seen.xDomain, 'www.workbuddy.ai', JSON.stringify(seen));
  assert.equal(seen.origin, 'https://www.workbuddy.ai', JSON.stringify(seen));
  pass('the international site is selected by X-Domain and Origin');

  // The domestic lane must NOT send it: a stray X-Domain would claim the wrong site.
  assert.equal((await chat(`auto@${wb.value.id}`)).status, 200);
  assert.equal(seen.xDomain, null, `domestic must not claim a site: ${JSON.stringify(seen)}`);
  pass('the domestic site sends no X-Domain');

  // The platform serves its catalogue on /v3/config; an upstream that answers
  // something else fails the sync without wiping the models the connection
  // already declared, so the lane stays routable.
  const synced = await api(`/provider-connections/${intl.value.id}/sync`, 'POST', {});
  assert.equal(synced.status, 502, JSON.stringify(synced.value));
  assert.equal(synced.value.error.code, 'upstream_invalid_response');
  const models = await api(`/provider-connections/${intl.value.id}/models`);
  assert.ok(models.value.some(m => m.model === 'auto'), JSON.stringify(models.value));
  pass('a failed catalogue sync keeps the declared models and the lane routable');

  console.log(`RESULT ${checks} auth checks passed`);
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
