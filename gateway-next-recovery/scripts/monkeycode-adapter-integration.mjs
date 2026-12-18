// MonkeyCode: model catalogue -> task creation -> WebSocket ACP event stream.
// The mock implements the WebSocket handshake and framed text messages by hand so
// the test needs no extra dependency; it proves the gateway really speaks WS.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { createHash } from 'node:crypto';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-monkeycode-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const SESSION = randomBytes(12).toString('hex');
const TASK_ID = 'task-' + randomBytes(4).toString('hex');
const MODEL_UUID = 'uuid-' + randomBytes(4).toString('hex');
let seen = { models: 0, task: null, wsQuery: null, wsCookie: null, frames: [] };

const WS_GUID = '258EAFA5-E914-47DA-95CA-C5AB0DC85B11';
// A server->client text frame (unmasked, opcode 1).
function textFrame(payload) {
  const body = Buffer.from(JSON.stringify(payload));
  if (body.length < 126) {
    return Buffer.concat([Buffer.from([0x81, body.length]), body]);
  }
  const header = Buffer.alloc(4);
  header[0] = 0x81;
  header[1] = 126;
  header.writeUInt16BE(body.length, 2);
  return Buffer.concat([header, body]);
}
// Minimal client->server frame reader: one frame at a time from a buffer.
function readFrame(buffer) {
  if (buffer.length < 2) return null;
  const masked = (buffer[1] & 0x80) !== 0;
  let length = buffer[1] & 0x7f;
  let offset = 2;
  if (length === 126) {
    if (buffer.length < 4) return null;
    length = buffer.readUInt16BE(2);
    offset = 4;
  }
  const maskOffset = offset;
  if (masked) offset += 4;
  if (buffer.length < offset + length) return null;
  let payload = buffer.subarray(offset, offset + length);
  if (masked) {
    const mask = buffer.subarray(maskOffset, maskOffset + 4);
    payload = Buffer.from(payload.map((byte, i) => byte ^ mask[i % 4]));
  }
  return { payload: payload.toString('utf8'), rest: buffer.subarray(offset + length) };
}

const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    if (req.url === '/api/v1/users/models') {
      seen.models++;
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({
        code: 0,
        data: { models: [{ id: 'monkeycode-agent', upstreamId: MODEL_UUID, cliName: 'opencode' }] },
      }));
    }
    if (req.url === '/api/v1/users/tasks') {
      seen.task = { cookie: req.headers.cookie ?? null, body: raw ? JSON.parse(raw) : null };
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ code: 0, data: { id: TASK_ID } }));
    }
    res.statusCode = 404;
    res.end('{}');
  });
});

upstream.on('upgrade', (req, socket) => {
  seen.wsQuery = req.url;
  seen.wsCookie = req.headers.cookie ?? null;
  const accept = createHash('sha1')
    .update(req.headers['sec-websocket-key'] + WS_GUID)
    .digest('base64');
  socket.write(
    'HTTP/1.1 101 Switching Protocols\r\n' +
    'Upgrade: websocket\r\n' +
    'Connection: Upgrade\r\n' +
    `Sec-WebSocket-Accept: ${accept}\r\n\r\n`,
  );

  let buffer = Buffer.alloc(0);
  let sentTaskEnded = false;
  socket.on('data', chunk => {
    buffer = Buffer.concat([buffer, chunk]);
    for (;;) {
      const frame = readFrame(buffer);
      if (!frame) break;
      buffer = frame.rest;
      let value = null;
      try { value = JSON.parse(frame.payload); } catch { continue; }
      seen.frames.push(value.type);
      if (value.type === 'user-input') {
        // Answer the way the platform does: thought, answer, then the end event.
        socket.write(textFrame({ type: 'task-update', data: { sessionUpdate: 'agent_thought_chunk', content: { text: 'INTERNAL_THOUGHT' } } }));
        socket.write(textFrame({ type: 'task-update', data: { sessionUpdate: 'agent_message_chunk', content: { text: 'Hello' } } }));
        socket.write(textFrame({ type: 'task-update', data: { sessionUpdate: 'agent_message_chunk', content: { text: ' agent' } } }));
        socket.write(textFrame({ type: 'task-update', data: { sessionUpdate: 'usage_update', usage: { inputTokens: 11, outputTokens: 4 } } }));
        sentTaskEnded = true;
        // A ping must be answered before the platform closes the turn.
        socket.write(textFrame({ type: 'ping' }));
        socket.write(textFrame({ type: 'task-ended' }));
        socket.end();
      }
    }
  });
  socket.on('error', () => {});
  void sentTaskEnded;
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
  assert.deepEqual(plugins.skipped, [], 'the MonkeyCode manifest must load');
  const plugin = plugins.plugins.find(p => p.id === 'monkeycode');
  assert.ok(plugin && plugin.runnable, JSON.stringify(plugin));
  pass('the MonkeyCode manifest loads as a runnable adapter');

  const source = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'monkeycode', base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'api_key',
    provider_id: 'monkeycode', implementation_id: 'monkeycode', enabled: true, allow_private: true,
    models: ['monkeycode-agent'], secret: SESSION,
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const key = await api('/keys', 'POST', { label: 'k' });
  assert.equal(key.status, 201);

  const response = await fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({
      model: `monkeycode-agent@${source.value.id}`,
      messages: [
        { role: 'system', content: 'be careful' },
        { role: 'user', content: 'fix it' },
      ],
    }),
  });
  const text = await response.text();
  // ACP would need an `auto-approve` decision frame before the agent starts, and
  // the gateway refuses to approve remote agent actions on the caller's behalf:
  // the manifest field is refused at load time and the adapter fails closed.
  assert.equal(response.status, 502, text);
  const refused = JSON.parse(text);
  assert.equal(refused.error?.code, 'upstream_requires_user_input', text);

  assert.equal(seen.models, 1);
  assert.equal(seen.task.cookie, `monkeycode_ai_session=${SESSION}`);
  assert.equal(seen.task.body.model_id, MODEL_UUID, 'the catalog UUID, not the model name');
  assert.equal(seen.task.body.cli_name, 'opencode');
  assert.equal(seen.task.body.system_prompt, 'be careful');
  assert.ok(seen.task.body.content.includes('[User]\nfix it'), seen.task.body.content);
  pass('the catalogue resolves the model to an upstream id and the task is created');

  assert.ok(seen.wsQuery.includes(`id=${TASK_ID}`), seen.wsQuery);
  assert.ok(seen.wsQuery.includes('mode=new'), seen.wsQuery);
  assert.equal(seen.wsCookie, `monkeycode_ai_session=${SESSION}`);
  // The gateway must not answer the decision prompt on the operator's behalf.
  assert.ok(!seen.frames.includes('auto-approve'), seen.frames.join(','));
  assert.ok(!seen.frames.includes('user-input'), seen.frames.join(','));
  pass('the WebSocket connects with the session cookie and sends no auto-approve frame');

  console.log(`RESULT ${checks} MonkeyCode checks passed`);
} finally {
  for (const child of children) {
    if (child.exitCode === null) {
      const exited = new Promise(resolve => child.once('exit', resolve));
      child.kill();
      await exited;
    }
  }
  // The gateway keeps its upstream socket alive for a while after the reply, so a
  // plain `close()` never fires. Drop the idle sockets before waiting on it.
  upstream.closeAllConnections?.();
  await Promise.race([
    new Promise(resolve => upstream.close(resolve)),
    new Promise(resolve => setTimeout(resolve, 2000)),
  ]);
  await rm(dir, { recursive: true, force: true });
}
