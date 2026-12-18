// Streaming-only aggregation: a truncated upstream stream must never become a
// successful single-response answer.
//
// A `streaming_only` source answers SSE even when the client asked for one JSON
// body, so the gateway collects the frames itself. The dangerous case is an
// upstream that dies mid-answer: it still delivers well-formed frames and then
// ends the body cleanly, which looks exactly like a short answer unless the
// gateway insists on an explicit terminal signal.
//
// Against a real gatewayd binary and a mock streaming-only upstream, this proves:
//   * frames then a clean end-of-body (no finish_reason, no [DONE]) is an error
//   * frames plus [DONE] is a success
//   * frames plus a non-empty finish_reason is a success
//   * an empty finish_reason is not a completion
//   * a stream of many small deltas past the aggregate ceiling is refused
//   * the same truncation is refused on the Anthropic entry point too
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';
import { fileURLToPath } from 'node:url';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const root = join(fileURLToPath(new URL('.', import.meta.url)), '..');
const pluginDir = join(root, 'examples', 'plugins');
const dir = await mkdtemp(join(tmpdir(), 'gateway-aggregate-'));
const adminToken = randomBytes(32).toString('hex');
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

/** What the mock upstream should do for the next chat request. */
let mode = 'truncated-then-eof';

function frame(content, reason) {
  return `data: ${JSON.stringify({
    id: 'chatcmpl-mock',
    object: 'chat.completion.chunk',
    created: 1,
    model: 'mock-model',
    choices: [{ index: 0, delta: { content }, finish_reason: reason }],
  })}\n\n`;
}

const upstream = createServer((req, res) => {
  if (!req.url.endsWith('/chat/completions')) {
    res.statusCode = 404;
    return res.end('{}');
  }
  let body = '';
  req.on('data', chunk => (body += chunk));
  req.on('end', () => {
    // A streaming-only relay refuses non-stream requests outright.
    const parsed = JSON.parse(body || '{}');
    if (parsed.stream !== true) {
      res.statusCode = 400;
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ error: { code: 'non_stream_unsupported' } }));
    }
    res.setHeader('content-type', 'text/event-stream');
    res.setHeader('cache-control', 'no-cache');
    if (mode === 'truncated-then-eof') {
      // The classic failure: content arrives, then the body just ends.
      res.write(frame('partial answer', null));
      return res.end();
    }
    if (mode === 'empty-reason-then-eof') {
      // Some relays send an empty finish_reason on every non-final frame.
      res.write(frame('partial answer', ''));
      return res.end();
    }
    if (mode === 'done-sentinel') {
      res.write(frame('complete answer', null));
      res.write('data: [DONE]\n\n');
      return res.end();
    }
    if (mode === 'finish-reason') {
      res.write(frame('complete answer', 'stop'));
      return res.end();
    }
    if (mode === 'oversized') {
      // Many small, individually valid frames whose sum exceeds the ceiling.
      const piece = 'x'.repeat(64 * 1024);
      for (let i = 0; i < 140; i++) res.write(frame(piece, null));
      res.write(frame('', 'stop'));
      return res.end();
    }
    res.statusCode = 500;
    res.end('{}');
  });
});
const listen = server => new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server.address().port)));

try {
  const upstreamPort = await listen(upstream);
  const reserve = createServer();
  const port = await listen(reserve);
  await new Promise(resolve => reserve.close(resolve));
  const base = `http://127.0.0.1:${port}`;
  const child = spawn(exe, [
    '--port', String(port),
    '--data-dir', join(dir, 'data'),
    '--key-file', join(dir, 'key'),
    '--plugin-dir', pluginDir,
  ], { env: { ...process.env, GATEWAY_ADMIN_TOKEN: adminToken }, stdio: ['ignore', 'pipe', 'pipe'] });
  children.add(child);
  let output = '';
  child.stdout.on('data', b => (output += b));
  child.stderr.on('data', b => (output += b));
  for (let i = 0; i < 150; i++) {
    if (child.exitCode !== null) throw new Error(output);
    try { if ((await fetch(base + '/healthz')).ok) break; } catch { /* wait */ }
    await new Promise(r => setTimeout(r, 80));
  }
  const admin = { 'x-gateway-admin': adminToken, 'content-type': 'application/json' };
  const api = async (path, method = 'GET', body) => {
    const r = await fetch(base + '/api/v1' + path, {
      method, headers: admin, body: body === undefined ? undefined : JSON.stringify(body),
    });
    const text = await r.text();
    let value = null;
    try { value = text ? JSON.parse(text) : null; } catch { value = text; }
    return { status: r.status, value };
  };

  // Onboard the streaming-only upstream: its implementation is the relay
  // manifest whose descriptor declares `streaming_only`.
  const source = await api('/provider-connections', 'POST', {
    provider_id: 'streaming-only-local',
    display_name: 'streaming-only mock',
    implementation_kind: 'first_party',
    implementation_id: 'client-relay-v2',
    base_url: `http://127.0.0.1:${upstreamPort}/v2`,
    auth_kind: 'api_key',
    capabilities: ['chat', 'stream', 'models'],
    enabled: true,
    allow_private: true,
    models: ['mock-model'],
    secret: 'mock-token-' + randomBytes(8).toString('hex'),
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const model = `mock-model@${source.value.id}`;

  const key = await api('/keys', 'POST', { label: 'aggregate' });
  assert.equal(key.status, 201, JSON.stringify(key.value));
  const bearer = { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' };
  const chat = async body => {
    const r = await fetch(base + '/v1/chat/completions', {
      method: 'POST', headers: bearer, body: JSON.stringify(body),
    });
    const text = await r.text();
    let value = null;
    try { value = text ? JSON.parse(text) : null; } catch { value = text; }
    return { status: r.status, value };
  };
  const messages = [{ role: 'user', content: 'hi' }];

  // 1. Frames then a clean EOF is a truncated answer, not a success.
  mode = 'truncated-then-eof';
  const truncated = await chat({ model, messages });
  assert.equal(truncated.status, 502, JSON.stringify(truncated.value));
  assert.equal(truncated.value.error.code, 'STREAM_TRUNCATED');
  pass('a stream that ends without a terminal signal is refused, not returned');

  // 2. An empty finish_reason is "not finished yet", not completion.
  mode = 'empty-reason-then-eof';
  const emptyReason = await chat({ model, messages });
  assert.equal(emptyReason.status, 502, JSON.stringify(emptyReason.value));
  assert.equal(emptyReason.value.error.code, 'STREAM_TRUNCATED');
  pass('an empty finish_reason does not count as completion');

  // 3. The [DONE] sentinel alone completes the answer.
  mode = 'done-sentinel';
  const done = await chat({ model, messages });
  assert.equal(done.status, 200, JSON.stringify(done.value));
  assert.equal(done.value.choices[0].message.content, 'complete answer');
  assert.equal(done.value.choices[0].finish_reason, 'stop');
  pass('a [DONE] sentinel produces one complete response');

  // 4. So does a non-empty finish_reason.
  mode = 'finish-reason';
  const reasoned = await chat({ model, messages });
  assert.equal(reasoned.status, 200, JSON.stringify(reasoned.value));
  assert.equal(reasoned.value.choices[0].finish_reason, 'stop');
  pass('a non-empty finish_reason produces one complete response');

  // 5. Many small deltas cannot exceed the aggregate ceiling.
  mode = 'oversized';
  const oversized = await chat({ model, messages });
  assert.equal(oversized.status, 502, JSON.stringify(oversized.value));
  assert.equal(oversized.value.error.code, 'AGGREGATE_TOO_LARGE');
  pass('the sum of many small deltas is bounded');

  // 6. The Anthropic entry point applies the same rule to the same upstream.
  mode = 'truncated-then-eof';
  const anthropic = await fetch(base + '/v1/messages', {
    method: 'POST',
    headers: { ...bearer, 'x-api-key': key.value.token, 'anthropic-version': '2023-06-01' },
    body: JSON.stringify({ model, max_tokens: 64, messages }),
  });
  const anthropicBody = await anthropic.json();
  assert.equal(anthropic.status, 502, JSON.stringify(anthropicBody));
  assert.equal(anthropicBody.error.code, 'STREAM_TRUNCATED');
  pass('the Anthropic entry point refuses the same truncated stream');

  // 7. And it still succeeds when the upstream completes properly.
  mode = 'finish-reason';
  const anthropicOk = await fetch(base + '/v1/messages', {
    method: 'POST',
    headers: { ...bearer, 'x-api-key': key.value.token, 'anthropic-version': '2023-06-01' },
    body: JSON.stringify({ model, max_tokens: 64, messages }),
  });
  const anthropicOkBody = await anthropicOk.json();
  assert.equal(anthropicOk.status, 200, JSON.stringify(anthropicOkBody));
  assert.equal(anthropicOkBody.content[0].text, 'complete answer');
  assert.equal(anthropicOkBody.stop_reason, 'end_turn');
  pass('the Anthropic entry point still answers when the stream completes');

  console.log(`RESULT ${checks} aggregation checks passed`);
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
