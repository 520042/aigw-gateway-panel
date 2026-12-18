// Kiro: AWS Event Stream binary frames decoded into one chat completion.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-kiro-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const TOKEN = 'at-' + randomBytes(6).toString('hex');
const ARN = 'arn:aws:codewhisperer:us-east-1:1:profile/' + randomBytes(4).toString('hex');
let seen = { headers: null, body: null };

// Build one AWS Event Stream frame: 4B total / 4B headersLen / 4B crc /
// headers / payload / 4B crc. Header values are length-prefixed strings (type 7).
function frame(eventType, payload) {
  const headers = [];
  for (const [name, value] of [
    [':message-type', 'event'],
    [':event-type', eventType],
    [':content-type', 'application/json'],
  ]) {
    headers.push(name.length, ...Buffer.from(name), 7);
    const v = Buffer.from(value);
    headers.push(v.length >> 8, v.length & 0xff, ...v);
  }
  const h = Buffer.from(headers);
  const body = Buffer.from(JSON.stringify(payload));
  const total = 12 + h.length + body.length + 4;
  const out = Buffer.alloc(total);
  out.writeUInt32BE(total, 0);
  out.writeUInt32BE(h.length, 4);
  out.writeUInt32BE(0, 8);
  h.copy(out, 12);
  body.copy(out, 12 + h.length);
  // trailing 4B crc stays zero (decoder does not verify CRC)
  return out;
}

const wire = Buffer.concat([
  frame('assistantResponseEvent', { content: '你' }),
  frame('reasoningContentEvent', { text: 'INTERNAL_THOUGHT' }),
  frame('assistantResponseEvent', { content: '好' }),
  frame('contextUsageEvent', { contextUsagePercentage: 12.5 }),
]);

const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    if (req.url === '/generateAssistantResponse') {
      seen.headers = req.headers;
      seen.body = raw ? JSON.parse(raw) : null;
      res.statusCode = 200;
      res.setHeader('content-type', 'application/vnd.amazon.eventstream');
      // Deliver in uneven chunks to prove the decoder is chunk-boundary safe.
      const cut = Math.floor(wire.length / 3);
      res.write(wire.subarray(0, cut));
      res.write(wire.subarray(cut, cut * 2));
      return res.end(wire.subarray(cut * 2));
    }
    res.statusCode = 404;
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
  const api = async (path, method = 'GET', bodyData) => {
    const response = await fetch(base + '/api/v1' + path, {
      method, headers: admin,
      body: bodyData === undefined ? undefined : JSON.stringify(bodyData),
    });
    const text = await response.text();
    let value = null;
    try { value = text ? JSON.parse(text) : null; } catch { value = text; }
    return { status: response.status, value };
  };

  const plugins = (await api('/plugins')).value;
  assert.deepEqual(plugins.skipped, [], 'the Kiro manifest must load');
  const plugin = plugins.plugins.find(p => p.id === 'kiro');
  assert.ok(plugin && plugin.runnable, JSON.stringify(plugin));
  pass('the Kiro manifest loads as a runnable adapter');

  const credential = JSON.stringify({ accessToken: TOKEN, profileArn: ARN });
  const source = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'kiro', base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    provider_id: 'kiro', implementation_id: 'kiro', enabled: true, allow_private: true, models: ['claude-sonnet-4.5'], secret: credential,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const key = await api('/keys', 'POST', { label: 'k' });
  assert.equal(key.status, 201);

  const send = stream => fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({
      model: `claude-sonnet-4.5@${source.value.id}`,
      stream,
      messages: [{ role: 'system', content: 'be brief' }, { role: 'user', content: 'hi' }],
    }),
  });

  const response = await send(false);
  const text = await response.text();
  assert.equal(response.status, 200, text);
  assert.equal(seen.headers.authorization, `Bearer ${TOKEN}`);
  assert.ok(seen.headers['x-amz-target'].includes('GenerateAssistantResponse'));
  assert.ok(seen.headers['amz-sdk-invocation-id']);
  pass('official AWS client headers and compound-token auth reach upstream');

  assert.equal(seen.body.profileArn, ARN);
  const message = seen.body.conversationState.currentMessage.userInputMessage;
  assert.equal(message.content, 'be brief\n\nhi');
  assert.equal(message.userInputMessageContext.tools[0].toolSpecification.name, 'no_tool_available');
  pass('the CodeWhisperer envelope carries profileArn and a placeholder tool');

  const parsed = JSON.parse(text);
  assert.equal(parsed.choices[0].message.content, '你好');
  assert.ok(!JSON.stringify(parsed).includes('INTERNAL_THOUGHT'), 'thought events must not be answers');
  assert.equal(parsed.choices[0].finish_reason, 'stop');
  pass('binary frames decode across chunks; thought excluded; one completion returned');

  // A streaming caller must also get a normal completion (adapter forces aggregation).
  seen.body = null;
  const streamResponse = await send(true);
  const streamText = await streamResponse.text();
  assert.equal(streamResponse.status, 200, streamText);
  assert.ok(seen.body, 'the streaming request still reached the binary upstream');
  // A streaming caller now really receives SSE frames: the adapter still forces
  // an upstream binary stream, but it no longer collapses the reply for a client
  // that asked for one (that collapse used to make `stream: true` mean JSON).
  const datas = streamText.split(/\r?\n/)
    .filter(line => line.startsWith('data:'))
    .map(line => line.slice(5).trim())
    .filter(Boolean);
  assert.ok(datas.length >= 2, `expected several SSE frames, got ${JSON.stringify(datas.slice(0, 3))}`);
  const assembled = datas
    .filter(data => data !== '[DONE]')
    .map(data => JSON.parse(data))
    .map(chunk => chunk.choices?.[0]?.delta?.content ?? '')
    .join('');
  assert.equal(assembled, '你好');
  // AWS Event Stream ends by closing the body: there is no `[DONE]` frame to
  // forward, and the gateway cannot invent one it never received.
  assert.ok(datas.length >= 2);
  assert.ok(!streamText.includes('INTERNAL_THOUGHT'), 'thought events must not reach the client');
  pass('streaming callers get SSE deltas that assemble to the same answer');

  console.log(`RESULT ${checks} Kiro checks passed`);
} finally {
  for (const child of children) {
    if (child.exitCode === null) {
      const exited = new Promise(resolve => child.once('exit', resolve));
      child.kill();
      await exited;
    }
  }
  upstream.closeAllConnections?.();
  await Promise.race([
    new Promise(resolve => upstream.close(resolve)),
    new Promise(resolve => setTimeout(resolve, 2000)),
  ]);
  await rm(dir, { recursive: true, force: true });
}
