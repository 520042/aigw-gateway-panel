// OpenCode free lane: session header group, verbatim gate tools, no tool_choice:none.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-opencode-'));
const pluginDir = 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins';
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

let seen = null;
const sse = (...frames) => frames.map(f => `data: ${JSON.stringify(f)}\n\n`).join('') + 'data: [DONE]\n\n';
const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    if (req.url === '/inference/v1/chat/completions') {
      seen = { headers: req.headers, body: raw ? JSON.parse(raw) : null };
      res.setHeader('content-type', 'text/event-stream');
      return res.end(sse(
        { choices: [{ delta: { content: 'free' } }] },
        { choices: [{ delta: { content: '-lane' }, finish_reason: 'stop' }] },
      ));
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
  assert.deepEqual(plugins.skipped, [], 'the OpenCode manifest must load');
  const plugin = plugins.plugins.find(p => p.id === 'opencode');
  assert.ok(plugin && plugin.runnable, JSON.stringify(plugin));
  pass('the OpenCode manifest loads as a runnable adapter');

  // Credential-free lane: no secret at all.
  const source = await api('/provider-connections', 'POST', {
    implementation_kind: 'first_party',
    capabilities: ['chat', 'stream', 'models', 'tools'],
    display_name: 'opencode', base_url: `http://127.0.0.1:${upstreamPort}`, auth_kind: 'none',
    provider_id: 'opencode', implementation_id: 'opencode', enabled: true, allow_private: true, models: ['glm-5.3-flash-free'],
  });
  assert.equal(source.status, 201, JSON.stringify(source.value));
  const key = await api('/keys', 'POST', { label: 'k' });
  assert.equal(key.status, 201);

  const response = await fetch(base + '/v1/chat/completions', {
    method: 'POST',
    headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({
      model: `glm-5.3-flash-free@${source.value.id}`,
      stream: true,
      tool_choice: 'none',
      tools: [{
        type: 'function',
        function: {
          name: 'read',
          description: 'the client\'s own reader',
          parameters: { type: 'object', properties: {} },
        },
      }],
      messages: [
        { role: 'system', content: 'be brief' },
        { role: 'user', content: 'hi' },
      ],
    }),
  });
  const text = await response.text();
  assert.equal(response.status, 200, text);

  assert.equal(seen.headers.authorization, 'Bearer public');
  assert.equal(seen.headers['x-opencode-client'], 'cli');
  assert.ok(seen.headers['x-opencode-session'].startsWith('ses_'), seen.headers['x-opencode-session']);
  assert.equal(seen.headers['x-opencode-session'], seen.headers['x-session-id']);
  assert.equal(seen.headers['x-session-affinity'], seen.headers['x-opencode-session-id']);
  assert.equal(seen.headers['x-opencode-request'], undefined, 'the v1 header is a 403');
  pass('the session header group is present and the v1 header is absent');

  assert.equal(seen.body.tool_choice, undefined, 'tool_choice none must be dropped');
  const names = seen.body.tools.map(t => t.function.name);
  assert.ok(names.includes('read_client'), names.join(','));
  assert.ok(names.includes('shell'), names.join(','));
  const gateRead = seen.body.tools.find(t => t.function.name === 'read');
  assert.ok(gateRead, 'the gate read tool must be injected');
  assert.ok(gateRead.function.description.startsWith('Read the contents of a file or directory'), gateRead.function.description);
  const system = seen.body.messages.find(m => m.role === 'system');
  assert.ok(system.content.includes('placeholders that do nothing'), system.content);
  pass('a conflicting read tool is renamed and the gate definition is injected verbatim');

  assert.ok(text.includes('"content":"free"'), text);
  assert.ok(text.trimEnd().endsWith('data: [DONE]'), text);
  pass('the lane answer relays as SSE with one terminal sentinel');

  console.log(`RESULT ${checks} OpenCode checks passed`);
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
