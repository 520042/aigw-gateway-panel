// P5 Anthropic entry conversion, end to end: a client speaking the Anthropic
// Messages protocol is served through an OpenAI-shaped upstream. Asserts the
// upstream receives the canonical (OpenAI) shape and the client receives the
// Anthropic shape — JSON body, SSE event stream and tool transports.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-anthropic-'));
const token = randomBytes(32).toString('hex');
const children = new Set();
const upstreamBodies = [];
const upstreamAuthz = [];
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const mock = createServer((req, res) => {
  let body = '';
  req.on('data', chunk => (body += chunk));
  req.on('end', () => {
    upstreamBodies.push({ path: req.url, body: body ? JSON.parse(body) : null });
    upstreamAuthz.push(req.headers.authorization ?? null);
    if (req.url === '/v1/models') {
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ object: 'list', data: [{ id: 'conv-model' }] }));
    }
    if (req.url === '/v1/chat/completions' && body && JSON.parse(body).stream === true) {
      const parsed = JSON.parse(body);
      res.setHeader('content-type', 'text/event-stream');
      res.write(`data: ${JSON.stringify({ choices: [{ index: 0, delta: { role: 'assistant', content: 'Hel' } }] })}\n\n`);
      res.write(`data: ${JSON.stringify({ choices: [{ index: 0, delta: { content: 'lo from upstream' } }, ], usage: { prompt_tokens: 9, completion_tokens: 4 } })}\n\n`);
      res.write(`data: ${JSON.stringify({ choices: [{ index: 0, delta: {}, finish_reason: 'stop' }] })}\n\n`);
      return res.end('data: [DONE]\n\n');
    }
    if (req.url === '/v1/chat/completions') {
      res.setHeader('content-type', 'application/json');
      const parsed = JSON.parse(body);
      const wantsTool = parsed.tools?.length;
      return res.end(JSON.stringify({
        choices: [{
          index: 0,
          finish_reason: wantsTool ? 'tool_calls' : 'stop',
          message: wantsTool
            ? { role: 'assistant', content: null, tool_calls: [{ id: 'call_9', type: 'function', function: { name: 'lookup', arguments: '{"q":"anthropic"}' } }] }
            : { role: 'assistant', content: 'converted answer' },
        }],
        usage: { prompt_tokens: 7, completion_tokens: 3, total_tokens: 10 },
      }));
    }
    res.statusCode = 404;
    res.end('{}');
  });
});
const listen = server => new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server.address().port)));

try {
  const mockPort = await listen(mock);
  const reserve = createServer();
  const port = await listen(reserve);
  await new Promise(resolve => reserve.close(resolve));
  const base = `http://127.0.0.1:${port}`;
  const child = spawn(exe, ['--port', String(port), '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key')], {
    env: { ...process.env, GATEWAY_ADMIN_TOKEN: token }, stdio: ['ignore', 'pipe', 'pipe'],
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
  const admin = { 'x-gateway-admin': token, 'content-type': 'application/json' };
  const api = async (path, method = 'GET', body) => {
    const r = await fetch(base + '/api/v1' + path, { method, headers: admin, body: body === undefined ? undefined : JSON.stringify(body), signal: AbortSignal.timeout(20000) });
    const text = await r.text();
    return { status: r.status, value: text ? JSON.parse(text) : null };
  };
  const source = await api('/provider-connections', 'POST', {
    provider_id: 'conv-local', display_name: '转换上游', implementation_kind: 'first_party',
    implementation_id: 'openai-compatible', base_url: `http://127.0.0.1:${mockPort}/v1`,
    auth_kind: 'none', models: ['conv-model'], capabilities: ['chat', 'stream', 'tools', 'models'],
    enabled: true, allow_private: true,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const model = `conv-model@${source.value.id}`;
  const key = await api('/keys', 'POST', { label: 'agent' });
  const client = { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' };

  // 1. Plain text, non-streaming: Anthropic in → OpenAI upstream → Anthropic out.
  const anthropicRequest = {
    model,
    max_tokens: 256,
    system: 'be brief',
    messages: [
      { role: 'user', content: 'hello' },
      { role: 'assistant', content: [{ type: 'text', text: 'hi' }] },
      { role: 'user', content: 'convert me' },
    ],
  };
  const answer = await fetch(base + '/v1/messages', { method: 'POST', headers: client, body: JSON.stringify(anthropicRequest) });
  const answerText = await answer.text();
  assert.equal(answer.status, 200, answerText);
  const message = JSON.parse(answerText);
  assert.equal(message.type, 'message');
  assert.equal(message.role, 'assistant');
  assert.equal(message.model, 'conv-model');
  assert.equal(message.stop_reason, 'end_turn');
  assert.equal(message.content[0].type, 'text');
  assert.equal(message.content[0].text, 'converted answer');
  assert.equal(message.usage.input_tokens, 7);
  assert.equal(message.usage.output_tokens, 3);
  // The upstream saw the canonical shape: system as a message, string contents.
  const upstream = upstreamBodies.find(h => h.path === '/v1/chat/completions').body;
  assert.equal(upstream.model, 'conv-model');
  assert.equal(upstream.messages[0].role, 'system');
  assert.equal(upstream.messages[0].content, 'be brief');
  assert.equal(upstream.messages[1].role, 'user');
  assert.equal(typeof upstream.messages[1].content, 'string');
  assert.equal(upstream.messages[2].role, 'assistant');
  assert.equal(typeof upstream.messages[2].content, 'string');
  assert.equal(upstream.stream, false);
  pass('text messages convert in both directions with usage');

  // 2. Tool definition + tool_use answer round trip.
  const toolAnswer = await fetch(base + '/v1/messages', {
    method: 'POST', headers: client,
    body: JSON.stringify({
      model, max_tokens: 64,
      tool_choice: { type: 'auto' },
      tools: [{ name: 'lookup', description: 'finds things', input_schema: { type: 'object', properties: { q: { type: 'string' } } } }],
      messages: [{ role: 'user', content: 'find it' }],
    }),
  });
  const toolText = await toolAnswer.text();
  assert.equal(toolAnswer.status, 200, toolText);
  const toolMessage = JSON.parse(toolText);
  assert.equal(toolMessage.stop_reason, 'tool_use');
  assert.equal(toolMessage.content[0].type, 'tool_use');
  assert.equal(toolMessage.content[0].id, 'call_9');
  assert.equal(toolMessage.content[0].name, 'lookup');
  assert.deepEqual(toolMessage.content[0].input, { q: 'anthropic' });
  const toolUpstream = upstreamBodies.at(-1).body;
  assert.equal(toolUpstream.tools[0].type, 'function');
  assert.equal(toolUpstream.tools[0].function.name, 'lookup');
  assert.deepEqual(toolUpstream.tools[0].function.parameters, { type: 'object', properties: { q: { type: 'string' } } });
  assert.equal(toolUpstream.tool_choice, 'auto');
  pass('tool definitions and tool_use answers convert');

  // 3. Tool result continues the conversation as an OpenAI tool message.
  const resultAnswer = await fetch(base + '/v1/messages', {
    method: 'POST', headers: client,
    body: JSON.stringify({
      model, max_tokens: 64,
      messages: [
        { role: 'user', content: 'find it' },
        { role: 'assistant', content: [{ type: 'tool_use', id: 'call_9', name: 'lookup', input: { q: 'anthropic' } }] },
        { role: 'user', content: [{ type: 'tool_result', tool_use_id: 'call_9', content: 'found: answer' }] },
      ],
    }),
  });
  assert.equal(resultAnswer.status, 200, await resultAnswer.text());
  const resultUpstream = upstreamBodies.at(-1).body;
  assert.equal(resultUpstream.messages[2].role, 'tool');
  assert.equal(resultUpstream.messages[2].tool_call_id, 'call_9');
  assert.equal(resultUpstream.messages[2].content, 'found: answer');
  pass('tool_result history maps to OpenAI tool messages');

  // 4. Streaming: OpenAI chunks become Anthropic SSE events.
  const streamAnswer = await fetch(base + '/v1/messages', {
    method: 'POST', headers: client,
    body: JSON.stringify({ model, max_tokens: 64, stream: true, messages: [{ role: 'user', content: 'hi' }] }),
  });
  assert.equal(streamAnswer.status, 200);
  assert.equal(streamAnswer.headers.get('content-type') ?? '', 'text/event-stream');
  const raw = await streamAnswer.text();
  const events = raw.split('\n\n').filter(Boolean).map(chunk => {
    const lines = chunk.split('\n');
    return { name: lines[0].slice('event: '.length), data: JSON.parse(lines[1].slice('data: '.length)) };
  });
  assert.equal(events[0].name, 'message_start');
  assert.equal(events[0].data.message.role, 'assistant');
  const deltas = events.filter(e => e.name === 'content_block_delta');
  const text = deltas.map(e => e.data.delta.text).join('');
  assert.equal(text, 'Hello from upstream');
  assert.equal(deltas[0].data.delta.type, 'text_delta');
  const stop = events.find(e => e.name === 'message_delta');
  assert.equal(stop.data.delta.stop_reason, 'end_turn');
  assert.equal(stop.data.usage.output_tokens, 4);
  assert.equal(events.at(-1).name, 'message_stop');
  pass('SSE stream translates to Anthropic events with usage and stop reason');

  // 5. Unsupported fields are rejected, never dropped.
  const rejected = await fetch(base + '/v1/messages', {
    method: 'POST', headers: client,
    body: JSON.stringify({ model, max_tokens: 64, top_k: 3, messages: [{ role: 'user', content: 'hi' }] }),
  });
  assert.equal(rejected.status, 400);
  assert.equal((await rejected.json()).error.code, 'UNSUPPORTED_PROTOCOL_FIELD');
  pass('unknown protocol fields fail loudly');

  console.log(`RESULT ${checks} anthropic conversion checks passed`);
} finally {
  for (const child of children) {
    if (child.exitCode === null) {
      const exited = new Promise(resolve => child.once('exit', resolve));
      child.kill();
      await exited;
    }
  }
  await new Promise(resolve => mock.close(resolve));
  await rm(dir, { recursive: true, force: true });
}
