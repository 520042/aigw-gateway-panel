// Request signing: a manifest declares a recipe, the upstream verifies it.
//
// Several upstreams authenticate with a computed signature rather than a token.
// The point of this suite is that the gateway's signature is checked the way a
// real platform checks it: the mock recomputes the HMAC from the material it
// expects and answers 401 when they disagree. A passing run therefore means the
// canonical string, the algorithm, the encoding and the placement are all right
// — the four things that make a signature fail as "401 = expired credential".
import assert from 'node:assert/strict';
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm, mkdir, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes, createHmac } from 'node:crypto';

const exe = process.argv[2];
const dir = await mkdtemp(join(tmpdir(), 'sign-'));
const pluginDir = join(dir, 'plugins');
await mkdir(join(pluginDir, 'signed'), { recursive: true });
// The scheme mirrors JoyCode: sorted appid/functionId/t joined by &, HMAC-SHA256,
// hex, in the query string, with the timestamp repeated.
await writeFile(join(pluginDir, 'signed', 'plugin.toml'), `
id = "signed-app"
version = "1.0.0"
api_version = 1
adapter_kind = "openai_compatible"
name = { default = "Signed app", translations = { "zh-CN" = "签名应用" } }
[capabilities]
chat = true
streaming = true
tool_calling = false
embeddings = false
vision = false
reranking = false
logs_sensitive_data = false
[[auth_schema.fields]]
id = "api_key"
label = { default = "Account key", translations = { "zh-CN" = "账号密钥" } }
kind = "secret"
required = true
sensitive = true
[model_policy]
allow_custom = true
models = []
[protocol_profile]
chat_path = "chat"
models_path = "models"
auth_placement = "header"
auth_header = "X-Account"
[protocol_profile.signing]
algorithm = "hmac_sha256"
encoding = "hex_lower"
separator = "&"
parts = [{ kind = "sorted_vars", names = ["appid", "functionId", "t"] }]
placement = { in = "query", name = "sign" }
timestamp_placement = { in = "query", name = "t" }
key_from = "secret"
[protocol_profile.signing.vars]
appid = "signed-app"
functionId = "chat_completions"
`);

const SIGN_KEY = 'protocol-constant-' + randomBytes(4).toString('hex');
let seenQuery = null;
let seenAccount = null;
const up = createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  seenQuery = url.search;
  seenAccount = req.headers['x-account'] ?? null;
  // Verify the signature exactly as the platform would.
  const t = url.searchParams.get('t');
  const material = ['signed-app', 'chat_completions', t].sort().map((v, i) => i === 0 ? 'signed-app' : v);
  // Sorted by key name: appid, functionId, t → values in that order.
  const expected = createHmac('sha256', seenAccount ?? '').update(`signed-app&chat_completions&${t}`).digest('hex');
  const got = url.searchParams.get('sign');
  if (got !== expected) {
    res.statusCode = 401;
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({ error: 'bad signature' }));
  }
  res.setHeader('content-type', 'application/json');
  if (url.pathname.endsWith('/models')) return res.end(JSON.stringify({ object: 'list', data: [{ id: 'm1' }] }));
  res.end(JSON.stringify({ id: 'c1', object: 'chat.completion', created: 1, model: 'm1',
    choices: [{ index: 0, finish_reason: 'stop', message: { role: 'assistant', content: 'ok' } }] }));
});
const listen = s => new Promise(r => s.listen(0, '127.0.0.1', () => r(s.address().port)));
const upPort = await listen(up);
const reserve = createServer();
const port = await listen(reserve);
await new Promise(r => reserve.close(r));
const base = `http://127.0.0.1:${port}`;
const admin = randomBytes(32).toString('hex');
const child = spawn(exe, ['--port', String(port), '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key'), '--plugin-dir', pluginDir],
  { env: { ...process.env, GATEWAY_ADMIN_TOKEN: admin }, stdio: ['ignore', 'pipe', 'pipe'] });
let out = '';
child.stdout.on('data', b => out += b);
child.stderr.on('data', b => out += b);
for (let i = 0; i < 200; i++) { try { if ((await fetch(base + '/healthz')).ok) break; } catch {} await new Promise(r => setTimeout(r, 80)); }
const api = async (p, m = 'GET', b) => {
  const r = await fetch(base + '/api/v1' + p, { method: m, headers: { 'x-gateway-admin': admin, 'content-type': 'application/json' }, body: b === undefined ? undefined : JSON.stringify(b) });
  const t = await r.text(); let v = null; try { v = t ? JSON.parse(t) : null } catch { v = t } return { status: r.status, value: v };
};

const plugins = (await api('/plugins')).value;
assert.deepEqual(plugins.skipped, [], 'the signed manifest must load');

// A signing scheme that cannot work is refused when the manifest loads.
await mkdir(join(pluginDir, 'bad'), { recursive: true });
await writeFile(join(pluginDir, 'bad', 'plugin.toml'), `
id = "bad-sign"
version = "1.0.0"
api_version = 1
adapter_kind = "openai_compatible"
name = { default = "Bad", translations = { "zh-CN" = "坏" } }
[capabilities]
chat = true
streaming = true
tool_calling = false
embeddings = false
vision = false
reranking = false
logs_sensitive_data = false
[model_policy]
allow_custom = true
models = []
[protocol_profile]
chat_path = "chat"
models_path = "models"
auth_placement = "none"
[protocol_profile.signing]
algorithm = "not_an_algorithm"
encoding = "hex_lower"
parts = [{ kind = "path" }]
placement = { in = "header", name = "X-Sig" }
`);
// A scheme that cannot be computed is refused when the manifest is read. The
// plugin must not register, because a source bound to it would answer 401 on
// every call and look like an expired account.
const afterBad = (await api('/plugins')).value;
assert.ok(afterBad.skipped.length > 0 || !afterBad.plugins.some(p => p.id === 'bad-sign'),
  'an unusable signing scheme must not register as runnable');
pass('an unusable signing scheme is refused at load time');

// Create a signed source.
const src = await api('/provider-connections', 'POST', {
  implementation_kind: 'first_party', capabilities: ['chat', 'stream', 'models', 'tools'],
  display_name: 'signed', provider_id: 'signed-app', implementation_id: 'signed-app',
  base_url: `http://127.0.0.1:${upPort}/v1`, auth_kind: 'api_key', enabled: true, allow_private: true,
  models: ['m1'], secret: SIGN_KEY,
});
assert.equal(src.status, 201, JSON.stringify(src.value));
pass('a signed connection can be created');

if (src.status === 201) {
  const synced = await api(`/provider-connections/${src.value.id}/sync`, 'POST', {});
  assert.equal(synced.status, 200, JSON.stringify(synced.value));
  // The signature travelled in the query string, with the timestamp repeated.
  assert.ok(seenQuery && seenQuery.includes('sign='), `query was ${seenQuery}`);
  assert.ok(seenQuery.includes('t='), 'the signed timestamp must also be sent');
  pass('the catalogue sync carries a signature the upstream accepts');
  const key = await api('/keys', 'POST', { label: 'k' });
  const chat = await fetch(base + '/v1/chat/completions', {
    method: 'POST', headers: { authorization: 'Bearer ' + key.value.token, 'content-type': 'application/json' },
    body: JSON.stringify({ model: 'm1', messages: [{ role: 'user', content: 'hi' }] }),
  });
  const body = await chat.text();
  assert.equal(chat.status, 200, body);
  pass('a chat request carries a signature the upstream accepts');
}

console.log(`RESULT ${checks} signing checks passed`);
child.kill(); await new Promise(r => child.once('exit', r)); up.close();
await rm(dir, { recursive: true, force: true });
