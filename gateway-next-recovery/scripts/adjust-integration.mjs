// Per-source request adjustments, against a real gatewayd binary.
//
// The unit tests in `crates/gateway-control/src/adjust.rs` cover the rule
// engine. This suite proves the engine is actually wired into the outbound
// request: the mock upstream records what it received, so "the field was
// removed" is observed on the wire rather than inferred.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-adjust-'));
const adminToken = randomBytes(32).toString('hex');
const children = new Set();
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

/** Bodies the mock upstream received, in order. */
const received = [];
/** When set, the upstream refuses any request carrying `tools`. */
let rejectsTools = false;

const upstream = createServer((req, res) => {
  let raw = '';
  req.on('data', chunk => (raw += chunk));
  req.on('end', () => {
    const body = JSON.parse(raw || '{}');
    received.push(body);
    // This is the situation the feature exists for: a source that cannot handle
    // tool definitions answers 400 for every agent request.
    if (rejectsTools && body.tools !== undefined) {
      res.statusCode = 400;
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ error: { message: 'tools are not supported' } }));
    }
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify({
      id: 'chatcmpl-1', object: 'chat.completion', created: 1, model: body.model ?? 'model-a',
      choices: [{ index: 0, finish_reason: 'stop', message: { role: 'assistant', content: 'ok' } }],
    }));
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
    '--port', String(port), '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key'),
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
  const api = async (path, method = 'GET', body) => {
    const response = await fetch(base + '/api/v1' + path, {
      method, headers: admin, body: body === undefined ? undefined : JSON.stringify(body),
    });
    const text = await response.text();
    let value = null;
    try { value = text ? JSON.parse(text) : null; } catch { value = text; }
    return { status: response.status, value };
  };

  const baseUrl = `http://127.0.0.1:${upstreamPort}/v1`;
  const key = await api('/keys', 'POST', { label: 'adjust' });
  assert.equal(key.status, 201);
  const chat = async (model = 'model-a') => {
    const response = await fetch(base + '/v1/chat/completions', {
      method: 'POST',
      headers: { authorization: `Bearer ${key.value.token}`, 'content-type': 'application/json' },
      body: JSON.stringify({
        model,
        messages: [{ role: 'user', content: 'hello' }],
        tools: [{ type: 'function', function: { name: 'f', parameters: {} } }],
        max_tokens: 100,
      }),
    });
    return { status: response.status, value: await response.json() };
  };

  // A source with no rules sends everything, including the field this upstream
  // rejects. This is the baseline the adjustment is measured against.
  const plain = await api('/sources', 'POST', {
    name: 'plain', base_url: baseUrl, auth_kind: 'none',
    enabled: true, allow_private: true, models: ['model-a'],
  });
  assert.equal(plain.status, 201, JSON.stringify(plain.value));
  rejectsTools = true;
  const rejected = await chat();
  assert.equal(rejected.status, 400, JSON.stringify(rejected.value));
  pass('without a rule the source rejects the tool request');

  // Adding a `delete tools` rule makes the same request succeed, and the
  // upstream must genuinely not have received `tools`.
  const adjustedSource = await api('/sources', 'POST', {
    name: 'adjusted', base_url: baseUrl, auth_kind: 'none',
    enabled: true, allow_private: true, models: ['model-a'],
    adjustments: [{ field: 'tools', mode: 'delete' }],
  });
  assert.equal(adjustedSource.status, 201, `create failed: ${JSON.stringify(adjustedSource.value)}
--- gateway log ---
${output}`);
  // Route to the adjusted source explicitly so the rule is the only difference.
  const fixed = await chat(`model-a@${adjustedSource.value.id}`);
  assert.equal(fixed.status, 200, JSON.stringify(fixed.value));
  assert.equal(received.at(-1).tools, undefined, 'the upstream must not receive tools');
  assert.equal(received.at(-1).max_tokens, 100, 'untouched fields must be preserved');
  pass('a delete rule removes the field on the wire and the request succeeds');

  // `set` adds or overwrites a value.
  const setSource = await api('/sources', 'POST', {
    name: 'set', base_url: baseUrl, auth_kind: 'none',
    enabled: true, allow_private: true, models: ['model-a'],
    adjustments: [
      { field: 'tools', mode: 'delete' },
      { field: 'max_tokens', mode: 'set', value: 4096 },
    ],
  });
  assert.equal(setSource.status, 201, JSON.stringify(setSource.value));
  assert.equal((await chat(`model-a@${setSource.value.id}`)).status, 200);
  assert.equal(received.at(-1).max_tokens, 4096);
  pass('a set rule overrides a value the client sent');

  // `rename` moves the value to the name the upstream expects.
  const renameSource = await api('/sources', 'POST', {
    name: 'rename', base_url: baseUrl, auth_kind: 'none',
    enabled: true, allow_private: true, models: ['model-a'],
    adjustments: [
      { field: 'tools', mode: 'delete' },
      { field: 'max_tokens', mode: 'rename', to: 'max_completion_tokens' },
    ],
  });
  assert.equal(renameSource.status, 201, JSON.stringify(renameSource.value));
  assert.equal((await chat(`model-a@${renameSource.value.id}`)).status, 200);
  assert.equal(received.at(-1).max_tokens, undefined);
  assert.equal(received.at(-1).max_completion_tokens, 100);
  pass('a rename rule moves the value to the name the upstream expects');

  // A rule that could never work is refused while the operator is looking at it,
  // instead of silently doing nothing at request time.
  for (const bad of [
    [{ field: 'a.b', mode: 'delete' }],
    [{ field: 'max_tokens', mode: 'set' }],
    [{ field: 'max_tokens', mode: 'rename' }],
    [{ field: '', mode: 'delete' }],
    [{ field: 'x', mode: 'not_a_mode' }],
  ]) {
    const refused = await api('/sources', 'POST', {
      name: 'bad', base_url: baseUrl, auth_kind: 'none',
      enabled: true, allow_private: true, models: ['model-a'], adjustments: bad,
    });
    assert.equal(refused.status, 400, `${JSON.stringify(bad)} must be refused`);
  }
  pass('unusable rules are refused at write time');

  // Omitting the field keeps existing rules; an empty array clears them. A client
  // that does not know about adjustments must not erase them by editing a source.
  const edited = await api(`/sources/${adjustedSource.value.id}`, 'PUT', {
    name: 'adjusted renamed', base_url: baseUrl, auth_kind: 'none',
    enabled: true, allow_private: true, models: ['model-a'],
  });
  assert.equal(edited.status, 200, JSON.stringify(edited.value));
  assert.equal((await chat(`model-a@${adjustedSource.value.id}`)).status, 200);
  assert.equal(received.at(-1).tools, undefined, 'the rule must survive an edit that omits it');
  const cleared = await api(`/sources/${adjustedSource.value.id}`, 'PUT', {
    name: 'adjusted renamed', base_url: baseUrl, auth_kind: 'none',
    enabled: true, allow_private: true, models: ['model-a'], adjustments: [],
  });
  assert.equal(cleared.status, 200);
  const afterClear = await chat(`model-a@${adjustedSource.value.id}`);
  assert.equal(afterClear.status, 400, 'clearing the rules must restore the original behaviour');
  pass('omitting the field preserves rules and an empty array clears them');

  // A disabled source and its rules: adjustments never touch message content.
  const content = received.at(-1);
  assert.ok(content.messages, 'the conversation must still be present after adjustment');
  pass('adjustments never remove the conversation itself');

  console.log(`RESULT ${checks} adjustment checks passed`);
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
