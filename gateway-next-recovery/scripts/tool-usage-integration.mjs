// O3 smoke: one tool-call answer and its usage through all three entries.
// The upstream is a loopback fixture; the gateway must transport the tool call,
// never execute it, and record the reported usage once per client call.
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
const dir = await mkdtemp(join(tmpdir(), 'gateway-tool-usage-'));
const fixture = () => randomBytes(32).toString('hex');
const adminToken = fixture();
const upstreamKey = fixture();
const prompt = `lookup-${fixture()}`;
const model = 'o3-fixture';
const callId = 'call_fixture_1';
const callArgs = '{"city":"Paris"}';
const outbound = [];
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };
let child;
let exit;
let stderr = '';

const mock = createServer(async (req, res) => {
  try {
    let raw = '';
    for await (const chunk of req) raw += chunk;
    const body = JSON.parse(raw);
    const valid = req.method === 'POST' && req.url === '/v1/chat/completions'
      && req.headers.authorization === `Bearer ${upstreamKey}`
      && body.model === model && body.messages?.[0]?.content === prompt;
    outbound.push({ valid, body });
    if (!valid) return res.writeHead(400).end();
    res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({
      id: 'chatcmpl-o3-fixture', object: 'chat.completion', created: 1, model,
      choices: [{
        index: 0,
        message: {
          role: 'assistant', content: null,
          tool_calls: [{ id: callId, type: 'function', function: { name: 'lookup', arguments: callArgs } }],
        },
        finish_reason: 'tool_calls',
      }],
      usage: { prompt_tokens: 11, completion_tokens: 5, total_tokens: 16 },
    }));
  } catch {
    outbound.push({ valid: false });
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
  const base = await new Promise((resolveReady, reject) => {
    const done = (fn, value) => { clearTimeout(timer); fn(value); };
    const timer = setTimeout(() => done(reject, new Error('fixture gateway startup timed out')), 15000);
    stdout.on('line', line => {
      const match = line.match(/preview (http:\/\/127\.0\.0\.1:\d+)\/app\/$/);
      if (match) done(resolveReady, match[1]);
    });
    child.once('error', error => done(reject, error));
    child.once('close', code => done(reject, new Error(`fixture gateway exited: ${code}`)));
  });
  const local = (path, { method = 'GET', headers, body } = {}) => {
    const url = new URL(path, base);
    assert.equal(url.origin, base);
    return fetch(url, { method, headers: { 'content-type': 'application/json', ...headers }, body: JSON.stringify(body), redirect: 'error', signal: AbortSignal.timeout(15000) });
  };
  const admin = { 'x-gateway-admin': adminToken };
  async function api(path, status, body) {
    const res = await local(`/api/v1${path}`, { method: body ? 'POST' : 'GET', headers: admin, body });
    assert.equal(res.status, status, path);
    return res.json();
  }
  const connection = await api('/provider-connections', 201, {
    provider_id: model, display_name: 'O3 fixture', implementation_kind: 'first_party',
    implementation_id: 'openai-compatible', base_url: `http://127.0.0.1:${mock.address().port}/v1`,
    allow_private: true, auth_kind: 'api_key', secret: upstreamKey,
    models: [model], capabilities: ['chat', 'stream', 'tools', 'models'], enabled: true,
  });
  const { key, token } = await api('/keys', 201, { label: 'O3 fixture' });
  assert.ok(connection.id && key.id && token);
  const auth = { authorization: `Bearer ${token}` };
  const target = `${model}@${connection.id}`;

  const chat = await local('/v1/chat/completions', {
    method: 'POST', headers: auth,
    body: { model: target, messages: [{ role: 'user', content: prompt }] },
  });
  assert.equal(chat.status, 200);
  const chatBody = await chat.json();
  const chatCall = chatBody.choices?.[0]?.message?.tool_calls?.[0];
  assert.equal(chatBody.choices?.[0]?.finish_reason, 'tool_calls');
  assert.equal(chatCall?.id, callId);
  assert.equal(chatCall?.type, 'function');
  assert.equal(chatCall?.function?.name, 'lookup');
  assert.equal(chatCall?.function?.arguments, callArgs);
  assert.deepEqual(chatBody.usage, { prompt_tokens: 11, completion_tokens: 5, total_tokens: 16 });
  pass('Chat transports the tool call and the reported usage unchanged');

  const messages = await local('/v1/messages', {
    method: 'POST', headers: auth,
    body: { model: target, max_tokens: 64, messages: [{ role: 'user', content: prompt }] },
  });
  assert.equal(messages.status, 200);
  const messagesBody = await messages.json();
  const toolUse = messagesBody.content?.find(block => block.type === 'tool_use');
  assert.ok(toolUse, JSON.stringify(messagesBody));
  assert.equal(toolUse.id, callId);
  assert.equal(toolUse.name, 'lookup');
  assert.deepEqual(toolUse.input, { city: 'Paris' });
  assert.equal(messagesBody.stop_reason, 'tool_use');
  assert.deepEqual(messagesBody.usage, { input_tokens: 11, output_tokens: 5 });
  pass('Messages turns the same call into a tool_use block with parsed input');

  const responses = await local('/v1/responses', {
    method: 'POST', headers: auth,
    body: { model: target, input: prompt },
  });
  assert.equal(responses.status, 200);
  const responsesBody = await responses.json();
  const item = responsesBody.output?.find(entry => entry.type === 'function_call');
  assert.ok(item, JSON.stringify(responsesBody));
  assert.equal(item.call_id, callId);
  assert.equal(item.name, 'lookup');
  assert.equal(item.arguments, callArgs);
  assert.deepEqual(responsesBody.usage, { input_tokens: 11, output_tokens: 5, total_tokens: 16 });
  pass('Responses emits a function_call item and the same usage');

  // Exactly one outbound call per client request: the gateway never follows a
  // tool call on its own, and never retries a successful answer.
  assert.equal(outbound.length, 3, `outbound=${outbound.length}`);
  for (const request of outbound) {
    assert.equal(request.valid, true);
    assert.equal(request.body.stream, false);
    assert.equal(request.body.messages.length, 1);
  }
  const records = await api('/requests', 200);
  assert.equal(records.length, 3, 'one request record per client call');
  for (const record of records) {
    assert.equal(record.status, 'success');
    assert.equal(record.source_id, connection.id);
    assert.equal(record.model, model);
    assert.equal(record.usage.input_tokens, 11);
    assert.equal(record.usage.output_tokens, 5);
    assert.equal(record.usage.total_tokens, 16);
    const attempts = await api(`/requests/${record.id}/attempts`, 200);
    assert.equal(attempts.length, 1, 'one attempt per client call');
  }
  pass('three client calls produce three outbound attempts and three settled records');

  child.kill();
  await exit;
  for (const sensitive of [adminToken, token, upstreamKey, prompt, callArgs]) {
    assert.ok(!stderr.includes(sensitive), 'fixture content or credential leaked to stderr');
  }
  pass('no fixture credential or body text entered stderr');
  console.log(`RESULT ${checks} tool/usage checks passed`);
} finally {
  if (child?.pid && child.exitCode === null && child.signalCode === null) child.kill();
  if (exit) await exit;
  if (mock.listening) await new Promise((done, reject) => mock.close(error => error ? reject(error) : done()));
  await rm(dir, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 });
}
