// The shipped JoyCode manifest reproduces the reference platform's signature.
//
// This is the strongest available check short of a real account: the mock
// rebuilds the signing material exactly as the main project's implementation
// does (values of appid / functionId / t in key order, joined by &, HMAC-SHA256
// with the published protocol key) and answers 401 when the gateway's signature
// differs. A pass therefore means the manifest declares a recipe the gateway
// computes correctly — not merely that the file parses.
import assert from 'node:assert/strict';
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes, createHmac } from 'node:crypto';

const exe = process.argv[2];
const dir = await mkdtemp(join(tmpdir(), 'joyv-'));
const SIGN_KEY = '0691a3f0b37b4a85aeb63ad0fc7db3ed';
let captured = null;

// Stand in for api-ai.jd.com: rebuild the material and check the signature
// exactly as the reference implementation would.
const up = createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const appid = url.searchParams.get('appid');
  const functionId = url.searchParams.get('functionId');
  const t = url.searchParams.get('t');
  const sign = url.searchParams.get('sign');
  const pairs = [['appid', appid], ['functionId', functionId], ['t', t]]
    .filter(([, v]) => v && v.length > 0)
    .sort((a, b) => a[0].localeCompare(b[0]));
  const material = pairs.map(([, v]) => v).join('&');
  const expected = createHmac('sha256', SIGN_KEY).update(material).digest('hex');
  captured = { path: url.pathname, material, expected, sign, ptKey: req.headers.ptkey ?? null };
  if (sign !== expected) {
    res.statusCode = 401;
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({ error: 'signature mismatch' }));
  }
  res.setHeader('content-type', 'application/json');
  if (url.pathname.endsWith('/models')) return res.end(JSON.stringify({ object: 'list', data: [{ id: 'joy-1' }] }));
  res.end(JSON.stringify({ id: 'c1', object: 'chat.completion', created: 1, model: 'joy-1',
    choices: [{ index: 0, finish_reason: 'stop', message: { role: 'assistant', content: 'ok' } }] }));
});
const listen = s => new Promise(r => s.listen(0, '127.0.0.1', () => r(s.address().port)));
const upPort = await listen(up);
const reserve = createServer();
const port = await listen(reserve);
await new Promise(r => reserve.close(r));
const base = `http://127.0.0.1:${port}`;
const admin = randomBytes(32).toString('hex');
const child = spawn(exe, ['--port', String(port), '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key'),
  '--plugin-dir', 'C:/Users/liang.zhao/Downloads/网关项目/gateway-next-recovery/examples/plugins'],
  { env: { ...process.env, GATEWAY_ADMIN_TOKEN: admin }, stdio: ['ignore', 'pipe', 'pipe'] });
let out = ''; child.stdout.on('data', b => out += b); child.stderr.on('data', b => out += b);
for (let i = 0; i < 200; i++) { try { if ((await fetch(base + '/healthz')).ok) break } catch {} await new Promise(r => setTimeout(r, 80)); }
const api = async (p, m = 'GET', b) => {
  const r = await fetch(base + '/api/v1' + p, { method: m, headers: { 'x-gateway-admin': admin, 'content-type': 'application/json' }, body: b === undefined ? undefined : JSON.stringify(b) });
  const t = await r.text(); let v = null; try { v = t ? JSON.parse(t) : null } catch { v = t } return { status: r.status, value: v };
};

const src = await api('/provider-connections', 'POST', {
  implementation_kind: 'first_party',
  capabilities: ['chat', 'stream', 'models', 'tools'],
  display_name: 'joycode', base_url: `http://127.0.0.1:${upPort}`, auth_kind: 'api_key',
  provider_id: 'joycode', implementation_id: 'joycode', enabled: true, allow_private: true, models: ['joy-1'],
  secret: 'ptkey-' + randomBytes(6).toString('hex'),
});
assert.equal(src.status, 201, JSON.stringify(src.value));
pass('the JoyCode source can be created from the shipped manifest');
if (src.status === 201) {
  const key = await api('/keys', 'POST', { label: 'k' });
  const chat = await fetch(base + '/v1/chat/completions', {
    method: 'POST', headers: { authorization: 'Bearer ' + key.value.token, 'content-type': 'application/json' },
    body: JSON.stringify({ model: 'joy-1', messages: [{ role: 'user', content: 'hi' }] }),
  });
  assert.equal(chat.status, 200, await chat.clone?.() ?? '');
  pass('the signature is accepted by a platform that verifies it independently');
  // The material is the three values in key order, with `t` last.
  assert.match(captured.material, /^joycode_ide&chat_completions&\d+$/);
  // The credential travelled in its own header, not as a bearer token.
  assert.ok(captured.ptKey && captured.ptKey.startsWith('ptkey-'), JSON.stringify(captured));
  // The path is the gateway's, not the stock OpenAI path.
  assert.equal(captured.path, '/api');
  pass('the material, the credential header and the path all match the platform');
}
console.log(`RESULT ${checks} JoyCode checks passed`);
child.kill(); await new Promise(r => child.once('exit', r)); up.close();
await rm(dir, { recursive: true, force: true });
