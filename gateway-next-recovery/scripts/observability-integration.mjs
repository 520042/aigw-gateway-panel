// Local M5 smoke test. All requests stay on listeners created by this script.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { randomBytes } from 'node:crypto';
import { createInterface } from 'node:readline';

assert.ok(process.argv[2], 'Pass the freshly built gatewayd executable');
const exe = resolve(process.argv[2]);
const dir = await mkdtemp(join(tmpdir(), 'gateway-observability-'));
const fixture = () => randomBytes(32).toString('hex');
const adminToken = fixture();
const upstreamKey = fixture();
const prompt = `prompt-${fixture()}`;
const reply = `reply-${fixture()}`;
const refusal = `refusal-${fixture()}`;
const model = 'm5-fixture';
const chatPath = '/v1/chat/completions';
const observations = [];
let upstreamStatus = 200;
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const mock = createServer(async (req, res) => {
  try {
    let raw = '';
    for await (const chunk of req) raw += chunk;
    const body = JSON.parse(raw);
    const valid = req.method === 'POST' && req.url === chatPath
      && req.headers.authorization === `Bearer ${upstreamKey}`
      && body.model === model && body.messages?.[0]?.content === prompt;
    observations.push(valid);
    const status = valid ? upstreamStatus : 400;
    res.writeHead(status, { 'content-type': 'application/json' });
    res.end(JSON.stringify(status === 200 ? {
      object: 'chat.completion', id: 'chatcmpl-m5-fixture', created: 1, model,
      choices: [{ index: 0, message: { role: 'assistant', content: reply }, finish_reason: 'stop' }],
    } : { error: { message: refusal } }));
  } catch {
    observations.push(false);
    res.writeHead(400).end();
  }
});

let child;
let exit;
const logs = [];
let stderr = '';
const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^GATEWAY_/i.test(key)));
const admin = { 'x-gateway-admin': adminToken };

try {
  mock.listen(0, '127.0.0.1');
  await once(mock, 'listening');
  child = spawn(exe, ['--host', '127.0.0.1', '--port', '0', '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key')], {
    env: { ...env, GATEWAY_ADMIN_TOKEN: adminToken }, stdio: ['ignore', 'pipe', 'pipe'],
  });
  exit = new Promise(resolve => child.once('close', resolve));
  const stdout = createInterface({ input: child.stdout });
  const errors = createInterface({ input: child.stderr });
  errors.on('line', line => {
    stderr += line + '\n';
    if (!line.startsWith('{')) return;
    let record;
    try { record = JSON.parse(line); } catch { return; }
    if (record.event === 'request') logs.push(record);
  });
  const base = await new Promise((resolve, reject) => {
    const done = (fn, result) => { clearTimeout(timer); fn(result); };
    const timer = setTimeout(() => done(reject, new Error('fixture gateway startup timed out')), 15000);
    stdout.on('line', line => {
      const match = line.match(/preview (http:\/\/127\.0\.0\.1:\d+)\/app\/$/);
      if (match) done(resolve, match[1]);
    });
    child.once('error', error => done(reject, error));
    child.once('close', code => done(reject, new Error(`fixture gateway exited: ${code}`)));
  });

  // Only this spawned gateway's exact loopback origin can be called, with no redirects.
  const local = (path, init) => {
    const url = new URL(path, base);
    assert.equal(url.origin, base);
    return fetch(url, { ...init, redirect: 'error', signal: AbortSignal.timeout(10000) });
  };
  async function api(path, method, body, expected) {
    const response = await local(`/api/v1${path}`, {
      method, headers: { ...admin, 'content-type': 'application/json' }, body: JSON.stringify(body),
    });
    assert.equal(response.status, expected, `${method} ${path}`);
    return response.json();
  }
  async function metrics() {
    const response = await local('/api/v1/metrics', { headers: admin });
    assert.equal(response.status, 200, 'authenticated metrics');
    assert.match(response.headers.get('content-type') ?? '', /^text\/plain\b/);
    const text = await response.text();
    const values = new Map();
    for (const line of text.split(/\r?\n/)) {
      if (!line || line.startsWith('#')) continue;
      const sample = line.match(/^(\w+)(\{[^}]*\})? (\d+)$/);
      assert.ok(sample, 'unexpected metric sample');
      const [, name, labels, value] = sample;
      if (labels) {
        assert.ok(['gateway_model_in_flight', 'gateway_model_peak_in_flight'].includes(name), 'unexpected labelled metric');
        assert.equal(labels, `{model="${model}"}`, 'only fixture model label is allowed');
      }
      assert.ok(!values.has(name), 'fixture must not emit duplicate samples');
      values.set(name, Number(value));
    }
    for (const name of [
      'gateway_uptime_seconds', 'gateway_requests_total', 'gateway_requests_failed',
      'gateway_requests_cancelled', 'gateway_plugin_unavailable', 'gateway_connections', 'gateway_connections_enabled',
    ]) assert.ok(values.has(name), `missing ${name}`);
    return { text, values };
  }

  const unauthorized = await local('/api/v1/metrics');
  assert.equal(unauthorized.status, 401);
  await unauthorized.text();
  const before = await metrics();
  pass('Prometheus endpoint requires admin auth and exposes current Provider metric names');

  const connection = await api('/provider-connections', 'POST', {
    provider_id: model, display_name: 'M5 fixture', implementation_kind: 'first_party',
    implementation_id: 'openai-compatible', base_url: `http://127.0.0.1:${mock.address().port}/v1`,
    allow_private: true, auth_kind: 'api_key', secret: upstreamKey,
    models: [model], capabilities: ['chat', 'models'], enabled: true,
  }, 201);
  const issued = await api('/keys', 'POST', { label: 'M5 fixture' }, 201);
  assert.ok(connection.id && issued.key?.id && issued.token);
  const clientHeaders = { authorization: `Bearer ${issued.token}`, 'content-type': 'application/json' };
  const clientMetrics = await local('/api/v1/metrics', { headers: clientHeaders });
  assert.equal(clientMetrics.status, 401, 'client access key cannot read admin metrics');
  await clientMetrics.text();

  const cases = [
    [chatPath, { messages: [{ role: 'user', content: prompt }] }, body => body.choices?.[0]?.message?.content],
    ['/v1/messages', { max_tokens: 32, messages: [{ role: 'user', content: prompt }] }, body => body.content?.[0]?.text],
    ['/v1/responses', { input: prompt }, body => body.output_text],
  ];
  const results = [];
  for (const [route, input, textOf] of cases) {
    const call = async (requestedModel = `${model}@${connection.id}`) => {
      const response = await local(route, {
        method: 'POST', headers: clientHeaders,
        body: JSON.stringify({ ...input, model: requestedModel, stream: false }),
      });
      return { status: response.status, id: response.headers.get('x-gateway-request-id'), body: await response.json() };
    };
    upstreamStatus = 200;
    const success = await call();
    assert.equal(success.status, 200, route);
    assert.ok(success.id, `${route} success is missing its request ID`);
    assert.ok(textOf(success.body) === reply, `${route} fixture response forwarded`);
    upstreamStatus = 429;
    const failure = await call();
    assert.equal(failure.status, 429, route);
    assert.equal(failure.body.error?.code, 'upstream_rate_limited', route);
    assert.ok(failure.body.error?.request_id, route);
    const rejection = await call('m5-unconfigured-model');
    assert.equal(rejection.status, 404, route);
    assert.equal(rejection.body.error?.code, 'MODEL_NOT_FOUND', route);
    assert.ok(rejection.body.error?.request_id, route);
    results.push({ route, success, failure, rejection });
  }
  assert.deepEqual(observations, Array(6).fill(true), 'only the six routed requests reach the fixture with the expected bearer and body');
  pass('Chat, Messages and Responses each route success and refusal; unknown models never reach upstream');

  const after = await metrics();
  for (const [name, delta] of Object.entries({
    gateway_connections: 1, gateway_connections_enabled: 1, gateway_requests_total: 6,
    gateway_requests_failed: 3, gateway_requests_cancelled: 0, gateway_plugin_unavailable: 0,
  })) assert.equal(after.values.get(name) - before.values.get(name), delta, `${name} delta`);
  assert.equal(after.values.get('gateway_model_in_flight'), 0);
  assert.equal(after.values.get('gateway_model_peak_in_flight'), 1);
  assert.ok(after.values.get('gateway_uptime_seconds') >= before.values.get('gateway_uptime_seconds'));
  pass('metrics record Provider gauge and request deltas, with settled model occupancy');

  // Close the child and drain stderr before counting lines. Kill only this test's child.
  child.kill();
  await exit;
  const fields = ['duration_ms', 'error_code', 'event', 'key_id', 'level', 'method', 'model', 'request_id', 'route', 'source_id', 'status', 'stream', 'ts'];
  function record(route, id, status, errorCode, routed) {
    const lines = logs.filter(line => line.request_id === id);
    const relevant = lines.filter(line => routed ? line.source_id === connection.id : line.source_id === null);
    assert.equal(relevant.length, 1, `expected one ${routed ? 'attributed' : 'rejection'} record for status ${status}`);
    for (const line of lines) assert.deepEqual(Object.keys(line).sort(), fields);
    const log = relevant[0];
    assert.equal(log.route, route);
    assert.equal(log.method, 'POST');
    assert.equal(log.status, status);
    assert.equal(log.error_code, errorCode);
    assert.equal(log.level, status === 200 ? 'info' : 'warn');
    assert.ok(Number.isInteger(log.duration_ms) && log.duration_ms >= 0);
    assert.ok(Number.isFinite(Date.parse(log.ts)));
    if (routed) {
      assert.equal(log.key_id, issued.key.id);
      assert.equal(log.model, model);
      assert.equal(log.stream, false);
    }
    return lines.length;
  }
  for (const { route, success, failure, rejection } of results) {
    assert.equal(record(route, success.id, 200, null, true), 1);
    assert.equal(record(route, failure.body.error.request_id, 429, 'upstream_rate_limited', true), 1);
    assert.equal(record(route, rejection.body.error.request_id, 404, 'MODEL_NOT_FOUND', false), 1);
  }
  pass('each of the nine client outcomes has exactly one correlated JSON request log');

  for (const sensitive of [adminToken, issued.token, upstreamKey, prompt, reply, refusal]) {
    assert.ok(!stderr.includes(sensitive) && !after.text.includes(sensitive), 'fixture content or credentials leaked to logs or metrics');
  }
  pass('no fixture keys, prompt, reply or upstream refusal text leak to stderr or metrics');
  console.log(`RESULT ${checks} observability checks passed`);
} finally {
  if (child && child.exitCode === null && child.signalCode === null && child.pid) child.kill();
  if (exit) await exit;
  if (mock.listening) await new Promise((done, reject) => mock.close(error => error ? reject(error) : done()));
  await rm(dir, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 });
}
