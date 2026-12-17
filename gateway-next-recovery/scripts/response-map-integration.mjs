// M3 smoke: a real gatewayd, an isolated manifest and DB, and a loopback upstream.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';

assert.ok(process.argv[2], 'Pass the freshly built gatewayd executable');
const exe = resolve(process.argv[2]);
const dir = await mkdtemp(join(tmpdir(), 'gateway-response-map-'));
const fixture = () => randomBytes(32).toString('hex');
const adminToken = fixture();
const upstreamKey = fixture();
const privateNote = fixture();
const prompt = `prompt-${fixture()}`;
const answer = `mapped-${fixture()}`;
const model = 'm3-fixture';
const implementation = 'm3-response-map';
const chatPath = '/v1/chat/completions';
const upstreamPath = '/v1/generate';
const observations = [];
let mode = 'good';
let checks = 0;
let child;
let exit;
let stderr = '';
const pass = name => { checks++; console.log(`PASS ${name}`); };
const stock = '{ "choices": [{"message":{"role":"assistant","content":"stock"},"finish_reason":"stop"}], "extension": true }';
const streamBody = 'data: {"choices":[{"delta":{"content":"plain SSE"},"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n';

const mock = createServer(async (req, res) => {
  try {
    let raw = '';
    for await (const chunk of req) raw += chunk;
    const body = JSON.parse(raw);
    const valid = req.method === 'POST' && [upstreamPath, chatPath].includes(req.url)
      && req.headers.authorization === `Bearer ${upstreamKey}`
      && body.model === model && body.messages?.[0]?.role === 'user'
      && body.messages?.[0]?.content === prompt && typeof body.stream === 'boolean';
    observations.push({ valid, path: req.url, stream: body.stream });
    if (!valid) return res.writeHead(400).end();
    if (mode === 'stock') return res.writeHead(200, { 'content-type': 'application/json' }).end(stock);
    if (mode === 'sse') return res.writeHead(200, { 'content-type': 'text/event-stream' }).end(streamBody);
    const payload = {
      payload: { results: [{ blocks: [{ text: mode === 'wrong-type' ? [answer] : answer }], halt: mode === 'missing' ? undefined : 'length' }] },
      billing: { received: 0, generated: mode === 'unknown' ? null : 7, total: mode === 'unknown' ? undefined : 7 },
      private_note: privateNote,
      ...(mode === 'error' ? { error: { type: 'rate_limit_error', message: privateNote } } : {}),
    };
    res.writeHead(200, { 'content-type': mode === 'wrong-mime' ? 'text/plain' : 'application/json; charset=utf-8' }).end(JSON.stringify(payload));
  } catch {
    observations.push({ valid: false });
    res.writeHead(400).end();
  }
});

try {
  const plugins = join(dir, 'plugins');
  const good = join(plugins, 'good');
  const bad = join(plugins, 'bad');
  const providerDir = join(dir, 'providers');
  await Promise.all([good, bad, providerDir].map(path => mkdir(path, { recursive: true })));
  const template = await readFile(new URL('../crates/gateway-plugin-registry/manifests/openai-compatible.toml', import.meta.url), 'utf8');
  const manifest = template.replace('id = "openai-compatible"', `id = "${implementation}"`)
    .replace('chat_path = "chat/completions"', 'chat_path = "generate"')
    .replace('tool_calling = true', 'tool_calling = false') + `
[protocol_profile.response_fields]
choices = "/payload/results"
content = "/blocks/0/text"
finish_reason = "/halt"
prompt_tokens = "/billing/received"
completion_tokens = "/billing/generated"
total_tokens = "/billing/total"
`;
  await writeFile(join(good, 'plugin.toml'), manifest);
  await writeFile(join(bad, 'plugin.toml'), manifest.replace(`id = "${implementation}"`, 'id = "m3-invalid"').replace('/blocks/0/text', '/blocks/*/text'));

  mock.listen(0, '127.0.0.1');
  await once(mock, 'listening');
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^GATEWAY_/i.test(key)));
  child = spawn(exe, ['--host', '127.0.0.1', '--port', '0', '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key'), '--plugin-dir', plugins, '--provider-dir', providerDir], {
    cwd: dir, env: { ...env, GATEWAY_ADMIN_TOKEN: adminToken }, stdio: ['ignore', 'pipe', 'pipe'],
  });
  exit = once(child, 'close');
  // A spawn error rejects readiness. Keep cleanup from masking that diagnosis.
  exit = exit.catch(() => []);
  const stdout = createInterface({ input: child.stdout });
  createInterface({ input: child.stderr }).on('line', line => { stderr += line + '\n'; });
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
  const local = (path, { method = 'GET', headers, body } = {}) => {
    const url = new URL(path, base);
    assert.equal(url.origin, base);
    return fetch(url, { method, headers: { 'content-type': 'application/json', ...headers }, body: JSON.stringify(body), redirect: 'error', signal: AbortSignal.timeout(10000) });
  };
  const admin = { 'x-gateway-admin': adminToken };
  async function api(path, status, body) {
    const res = await local(`/api/v1${path}`, { method: body ? 'POST' : 'GET', headers: admin, body });
    assert.equal(res.status, status, path);
    return res.json();
  }
  const catalog = await api('/plugins', 200);
  const row = catalog.plugins.find(row => row.id === implementation);
  assert.equal(row?.runnable, true);
  assert.equal(row.protocol_profile.response_fields.content, '/blocks/0/text');
  assert.ok(!catalog.plugins.some(row => row.id === 'm3-invalid'));
  assert.ok(catalog.skipped.some(entry => entry.code === 'manifest_invalid_descriptor'));
  pass('valid map is registered and wildcard declaration is rejected');

  const input = {
    display_name: 'M3 fixture', implementation_kind: 'first_party',
    base_url: `http://127.0.0.1:${mock.address().port}/v1`, allow_private: true,
    auth_kind: 'api_key', secret: upstreamKey, models: [model], capabilities: ['chat', 'stream', 'models'], enabled: true,
  };
  const mapped = await api('/provider-connections', 201, { ...input, provider_id: implementation, implementation_id: implementation });
  const ordinary = await api('/provider-connections', 201, { ...input, provider_id: 'm3-stock', implementation_id: 'openai-compatible' });
  const { token } = await api('/keys', 201, { label: 'M3 fixture' });
  assert.ok(mapped.id && ordinary.id && token);
  const auth = { authorization: `Bearer ${token}` };
  const messages = [{ role: 'user', content: prompt }];
  const requestModel = `${model}@${mapped.id}`;
  const send = (path = chatPath, body = {}) => local(path, { method: 'POST', headers: auth, body: { model: requestModel, stream: false, ...body } });

  const chat = await send(chatPath, { messages });
  assert.equal(chat.status, 200);
  const chatId = chat.headers.get('x-gateway-request-id');
  assert.ok(chatId);
  const chatBody = await chat.json();
  assert.equal(chatBody.object, 'chat.completion');
  assert.equal(chatBody.model, model);
  assert.deepEqual(chatBody.choices, [{ index: 0, message: { role: 'assistant', content: answer }, finish_reason: 'length' }]);
  assert.deepEqual(chatBody.usage, { prompt_tokens: 0, completion_tokens: 7, total_tokens: 7 });
  for (const key of ['payload', 'billing', 'private_note']) assert.ok(!(key in chatBody));
  pass('Chat returns mapped text, finish reason and real counters, not the vendor envelope');

  const messagesRes = await send('/v1/messages', { messages, max_tokens: 24 });
  assert.equal(messagesRes.status, 200);
  const messageBody = await messagesRes.json();
  assert.deepEqual(messageBody.content, [{ type: 'text', text: answer }]);
  assert.equal(messageBody.stop_reason, 'max_tokens');
  assert.deepEqual(messageBody.usage, { input_tokens: 0, output_tokens: 7 });
  const responsesRes = await send('/v1/responses', { input: prompt });
  assert.equal(responsesRes.status, 200);
  const responsesBody = await responsesRes.json();
  assert.ok(responsesBody.output_text === answer);
  assert.deepEqual(responsesBody.usage, { input_tokens: 0, output_tokens: 7, total_tokens: 7 });
  pass('Messages and Responses receive the mapped text and counters in their own shapes');

  mode = 'unknown';
  const partial = await send(chatPath, { messages });
  assert.equal(partial.status, 200);
  assert.deepEqual((await partial.json()).usage, { prompt_tokens: 0 });
  for (const [state, status, code] of [
    ['missing', 502, 'upstream_invalid_response'], ['wrong-type', 502, 'upstream_invalid_response'],
    ['error', 429, 'upstream_rate_limited'], ['wrong-mime', 502, 'UNEXPECTED_CONTENT_TYPE'],
  ]) {
    mode = state;
    const res = await send(chatPath, { messages });
    assert.equal(res.status, status, state);
    const text = await res.text();
    assert.equal(JSON.parse(text).error.code, code, state);
    assert.ok(!text.includes(privateNote) && !text.includes(answer));
  }
  pass('unknown counters stay absent; missing, mistyped, non-JSON and error replies do not become completions');

  mode = 'good';
  const unmapped = await send(chatPath, { model: `${model}@${ordinary.id}`, messages });
  assert.equal(unmapped.status, 502);
  assert.equal((await unmapped.json()).error.code, 'upstream_invalid_response');
  mode = 'stock';
  const standard = await send(chatPath, { model: `${model}@${ordinary.id}`, messages });
  assert.equal(standard.status, 200);
  assert.equal(await standard.text(), stock);
  mode = 'sse';
  const stream = await send(chatPath, { messages, stream: true });
  assert.equal(stream.status, 200);
  assert.match(stream.headers.get('content-type'), /^text\/event-stream/);
  assert.equal(await stream.text(), streamBody);
  assert.deepEqual(observations, [
    ...Array.from({ length: 8 }, () => ({ valid: true, path: upstreamPath, stream: false })),
    ...Array.from({ length: 2 }, () => ({ valid: true, path: chatPath, stream: false })),
    { valid: true, path: upstreamPath, stream: true },
  ]);
  pass('unmapped connection rejects the same vendor JSON, preserves standard JSON bytes, and mapped SSE stays untouched');

  const record = (await api('/requests', 200)).find(row => row.id === chatId);
  assert.equal(record?.status, 'success');
  assert.equal(record.source_id, mapped.id);
  assert.equal(record.usage.input_tokens, 0);
  assert.equal(record.usage.output_tokens, 7);
  assert.equal(record.usage.total_tokens, 7);
  child.kill();
  await exit;
  for (const sensitive of [adminToken, token, upstreamKey, privateNote, prompt, answer]) {
    assert.ok(!stderr.includes(sensitive), 'fixture content or credential leaked in stderr');
  }
  pass('request journal accounts for the mapped counters and stderr does not leak fixture data');
  console.log(`RESULT ${checks} response mapping checks passed`);
} finally {
  if (child?.pid && child.exitCode === null && child.signalCode === null) child.kill();
  if (exit) await exit;
  if (mock.listening) await new Promise((done, reject) => mock.close(err => err ? reject(err) : done()));
  await rm(dir, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 });
}
