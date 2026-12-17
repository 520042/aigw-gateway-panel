// P6 explicit model routes: ambiguity is an error, aliases are the only
// disambiguation, and every alias is a stable name an agent can call.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass the freshly built gatewayd executable');
const dir = await mkdtemp(join(tmpdir(), 'gateway-routes-'));
const token = randomBytes(32).toString('hex');
const children = new Set();
const seenModels = [];
let upstreamHits = 0;
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };

const mock = createServer((req, res) => {
  let body = '';
  req.on('data', chunk => (body += chunk));
  req.on('end', () => {
    if (req.url === '/v1/models') {
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({ object: 'list', data: [{ id: 'shared-model' }, { id: 'unique-model' }] }));
    }
    if (req.url === '/v1/chat/completions') {
      upstreamHits++;
      seenModels.push(JSON.parse(body).model);
      res.setHeader('content-type', 'application/json');
      return res.end(JSON.stringify({
        choices: [{ index: 0, finish_reason: 'stop', message: { role: 'assistant', content: `answered as ${JSON.parse(body).model}` } }],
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
  const base_url = `http://127.0.0.1:${mockPort}/v1`;
  const alpha = (await api('/sources', 'POST', { name: 'A', base_url, auth_kind: 'none', models: ['shared-model', 'unique-model'], enabled: true, allow_private: true })).value.id;
  const beta = (await api('/sources', 'POST', { name: 'B', base_url, auth_kind: 'none', models: ['shared-model', 'renamed-target'], enabled: true, allow_private: true })).value.id;
  const key = (await api('/keys', 'POST', { label: 'agent' })).value.token;
  const chat = async model => {
    const r = await fetch(base + '/v1/chat/completions', {
      method: 'POST', headers: { authorization: `Bearer ${key}`, 'content-type': 'application/json' },
      body: JSON.stringify({ model, messages: [{ role: 'user', content: 'hi' }] }),
      signal: AbortSignal.timeout(20000),
    });
    const text = await r.text();
    return { status: r.status, value: text ? JSON.parse(text) : null };
  };

  // 1. Ambiguity is never resolved automatically.
  const ambiguous = await chat('shared-model');
  assert.equal(ambiguous.status, 409);
  assert.equal(ambiguous.value.error.code, 'AMBIGUOUS_MODEL');
  assert.equal(upstreamHits, 0);
  pass('same-name models on two sources fail closed with AMBIGUOUS_MODEL');

  // 2. An unambiguous direct model still works without any route.
  const direct = await chat('unique-model');
  assert.equal(direct.status, 200, JSON.stringify(direct.value));
  assert.equal(seenModels.at(-1), 'unique-model');
  pass('unambiguous models resolve directly as before');

  // 3. Explicit alias routes to exactly one source.
  const saved = await api('/routes', 'PUT', { alias: 'stable-name', source_id: alpha, model: 'shared-model' });
  assert.equal(saved.status, 201, JSON.stringify(saved.value));
  const routed = await chat('stable-name');
  assert.equal(routed.status, 200, JSON.stringify(routed.value));
  assert.equal(seenModels.at(-1), 'shared-model');
  const routes = await api('/routes');
  assert.equal(routes.value.find(r => r.alias === 'stable-name').source_id, alpha);
  assert.ok(routes.value.find(r => r.alias === 'stable-name').last_used_at > 0, 'route usage must be recorded');
  pass('alias resolves to its pinned source and records usage');

  // 4. The alias is callable while the ambiguous raw name still fails closed.
  const stillAmbiguous = await chat('shared-model');
  assert.equal(stillAmbiguous.status, 409);
  assert.equal((await chat(`stable-name@${beta}`)).status, 404, 'an explicit source that lacks the model is simply not found');
  const explicit = await chat(`stable-name@${alpha}`);
  assert.equal(explicit.status, 200, JSON.stringify(explicit.value));
  assert.equal(seenModels.at(-1), 'shared-model');
  pass('explicit model@source selection keeps working alongside routes');

  // 4b. An explicit model@source must never be overridden by an alias that
  //     happens to use the same name. A provides `m`, the alias `m` is pinned
  //     to B/n: `m@A` must send m to A, not n to B.
  assert.equal((await api('/routes', 'PUT', { alias: 'unique-model', source_id: beta, model: 'renamed-target' })).status, 201);
  const explicitWins = await chat(`unique-model@${alpha}`);
  assert.equal(explicitWins.status, 200, JSON.stringify(explicitWins.value));
  assert.equal(seenModels.at(-1), 'unique-model', 'explicit @source must beat an alias of the same name');
  // The same name without a source still follows the alias.
  const aliasWins = await chat('unique-model');
  assert.equal(aliasWins.status, 200, JSON.stringify(aliasWins.value));
  assert.equal(seenModels.at(-1), 'renamed-target');
  pass('explicit @source always beats an alias; the bare name still follows it');

  // 5. The alias is discoverable in /v1/models.
  const catalog = await fetch(base + '/v1/models', { headers: { authorization: `Bearer ${key}` } }).then(r => r.json());
  assert.ok(catalog.data.some(entry => entry.id === 'stable-name'));
  assert.ok(catalog.data.some(entry => entry.id === `shared-model@${beta}`));
  pass('aliases are advertised in the model catalog');

  // 6. Invalid routes are rejected: unknown model, unknown source, bad alias.
  assert.equal((await api('/routes', 'PUT', { alias: 'x', source_id: alpha, model: 'missing-model' })).status, 400);
  assert.equal((await api('/routes', 'PUT', { alias: 'x', source_id: 'src_missing', model: 'shared-model' })).status, 404);
  assert.equal((await api('/routes', 'PUT', { alias: 'has space', source_id: alpha, model: 'shared-model' })).status, 400);
  assert.equal((await api('/routes', 'PUT', { alias: 'a@b', source_id: alpha, model: 'shared-model' })).status, 400);
  pass('invalid route definitions are refused');

  // 7. Deleting the route removes availability again.
  assert.equal((await api('/routes/stable-name', 'DELETE')).status, 204);
  assert.equal((await chat('stable-name')).status, 404);
  pass('deleting a route removes the alias immediately');

  // 8. A route named exactly like the ambiguous model disambiguates it.
  assert.equal((await api('/routes', 'PUT', { alias: 'shared-model', source_id: beta, model: 'shared-model' })).status, 201);
  const disambiguated = await chat('shared-model');
  assert.equal(disambiguated.status, 200);
  assert.equal(seenModels.at(-1), 'shared-model');
  assert.equal((await chat(`shared-model@${alpha}`)).status, 200, 'explicit selection must still bypass the route');
  pass('a route on the ambiguous name itself makes bare calls deterministic');

  // 9. A stale alias target fails loudly instead of silently rerouting, and
  //    comes back once the target model is restored.
  await api(`/sources/${beta}`, 'PUT', { name: 'B', base_url, auth_kind: 'none', models: ['shared-model'], enabled: true, allow_private: true });
  const broken = await chat('unique-model');
  assert.equal(broken.status, 409, JSON.stringify(broken.value));
  assert.equal(broken.value.error.code, 'ROUTE_TARGET_UNAVAILABLE');
  // A target that lost its model is not callable, so the catalog must stop
  // advertising that alias: an agent that discovered it here would read the 409
  // as an upstream fault rather than a routing problem. Alpha serves a real
  // model of the same name, but it is advertised only in its explicit
  // `model@source` form — the bare name belonged to the alias.
  const staleCatalog = await fetch(base + '/v1/models', { headers: { authorization: `Bearer ${key}` } }).then(r => r.json());
  const bare = staleCatalog.data.filter(entry => entry.id === 'unique-model');
  assert.deepEqual(bare, [], `the broken alias must leave the catalog: ${JSON.stringify(staleCatalog.data)}`);
  assert.ok(
    staleCatalog.data.some(entry => entry.id === `unique-model@${alpha}`),
    'the underlying model stays addressable through its explicit form',
  );
  // Restoring the target model revives the alias.
  await api(`/sources/${beta}`, 'PUT', { name: 'B', base_url, auth_kind: 'none', models: ['shared-model', 'renamed-target'], enabled: true, allow_private: true });
  assert.equal((await chat('unique-model')).status, 200);
  const liveCatalog = await fetch(base + '/v1/models', { headers: { authorization: `Bearer ${key}` } }).then(r => r.json());
  assert.ok(liveCatalog.data.some(entry => entry.id === 'unique-model'));
  pass('broken alias targets fail loudly, leave the catalog, and recover');

  // 10. A failover chain: an alias with two targets keeps working when the
  //     first one becomes unavailable, without the client knowing.
  const chain = await api('/routes', 'PUT', {
    alias: 'chained',
    targets: [
      { source_id: alpha, model: 'shared-model' },
      { source_id: beta, model: 'renamed-target' },
    ],
  });
  assert.equal(chain.status, 201, JSON.stringify(chain.value));
  assert.equal(chain.value.source_id, alpha, 'the first target stays the alias primary');
  // Primary is usable, so it answers.
  assert.equal((await chat('chained')).status, 200);
  assert.equal(seenModels.at(-1), 'shared-model');
  // Disable the primary source: the alias must fall through to the second
  // target rather than failing, because a chain exists precisely for this.
  await api(`/sources/${alpha}`, 'PUT', { name: 'A', base_url, auth_kind: 'none', models: ['shared-model', 'unique-model'], enabled: false, allow_private: true });
  const failedOver = await chat('chained');
  assert.equal(failedOver.status, 200, JSON.stringify(failedOver.value));
  assert.equal(seenModels.at(-1), 'renamed-target', 'the chain must use its fallback target');
  await api(`/sources/${alpha}`, 'PUT', { name: 'A', base_url, auth_kind: 'none', models: ['shared-model', 'unique-model'], enabled: true, allow_private: true });
  pass('a failover chain falls through to the next available target');

  // 11. When every target is unavailable the alias fails loudly, and a chain
  //     with a duplicate destination is refused at write time.
  await api(`/sources/${alpha}`, 'PUT', { name: 'A', base_url, auth_kind: 'none', models: ['shared-model', 'unique-model'], enabled: false, allow_private: true });
  await api(`/sources/${beta}`, 'PUT', { name: 'B', base_url, auth_kind: 'none', models: ['shared-model'], enabled: false, allow_private: true });
  const allDown = await chat('chained');
  assert.equal(allDown.status, 409, JSON.stringify(allDown.value));
  assert.equal(allDown.value.error.code, 'ROUTE_TARGET_UNAVAILABLE');
  const duplicate = await api('/routes', 'PUT', {
    alias: 'dup',
    targets: [
      { source_id: alpha, model: 'shared-model' },
      { source_id: alpha, model: 'shared-model' },
    ],
  });
  assert.equal(duplicate.status, 400);
  const tooMany = await api('/routes', 'PUT', {
    alias: 'many',
    targets: Array.from({ length: 9 }, () => ({ source_id: alpha, model: 'shared-model' })),
  });
  assert.equal(tooMany.status, 400);
  // Restore both sources: later assertions must not inherit a disabled source.
  await api(`/sources/${alpha}`, 'PUT', { name: 'A', base_url, auth_kind: 'none', models: ['shared-model', 'unique-model'], enabled: true, allow_private: true });
  await api(`/sources/${beta}`, 'PUT', { name: 'B', base_url, auth_kind: 'none', models: ['shared-model', 'renamed-target'], enabled: true, allow_private: true });
  pass('an exhausted chain fails as ROUTE_TARGET_UNAVAILABLE and bad chains are refused');

  // 12. Deleting the alias removes its chain too, so a later alias of the same
  //     name cannot inherit stale fallbacks. Uses its own alias so the earlier
  //     assertions' state is untouched.
  const ghostAlias = 'ghost-chain';
  // Both targets must be callable right now, or the route is refused at write
  // time; beta no longer serves `renamed-target` at this point in the run.
  await api(`/sources/${beta}`, 'PUT', { name: 'B', base_url, auth_kind: 'none', models: ['shared-model', 'renamed-target'], enabled: true, allow_private: true });
  await api('/routes', 'PUT', {
    alias: ghostAlias,
    targets: [
      { source_id: alpha, model: 'shared-model' },
      { source_id: beta, model: 'renamed-target' },
    ],
  });
  assert.equal((await chat(ghostAlias)).status, 200);
  await api(`/sources/${alpha}`, 'PUT', { name: 'A', base_url, auth_kind: 'none', models: ['shared-model', 'unique-model'], enabled: false, allow_private: true });
  // The fallback answers, so the chain is live.
  assert.equal((await chat(ghostAlias)).status, 200);
  // Delete the route and recreate it with only the primary target. Do the
  // rewrite while alpha is still enabled: a route to a disabled source cannot be
  // written at all, and that refusal would mask what this step is testing.
  await api(`/sources/${alpha}`, 'PUT', { name: 'A', base_url, auth_kind: 'none', models: ['shared-model', 'unique-model'], enabled: true, allow_private: true });
  assert.equal((await api(`/routes/${ghostAlias}`, 'DELETE')).status, 204);
  assert.equal(
    (await api('/routes', 'PUT', { alias: ghostAlias, source_id: alpha, model: 'shared-model' })).status,
    201,
  );
  // Now disable the only target. If the old chain survived, the call would still
  // succeed through the deleted fallback; it must instead fail as unavailable.
  await api(`/sources/${alpha}`, 'PUT', { name: 'A', base_url, auth_kind: 'none', models: ['shared-model', 'unique-model'], enabled: false, allow_private: true });
  const noGhost = await chat(ghostAlias);
  assert.equal(noGhost.status, 409, JSON.stringify(noGhost.value));
  await api(`/routes/${ghostAlias}`, 'DELETE');
  // Restore alpha so nothing after this depends on a disabled source.
  await api(`/sources/${alpha}`, 'PUT', { name: 'A', base_url, auth_kind: 'none', models: ['shared-model', 'unique-model'], enabled: true, allow_private: true });
  pass('deleting a route discards its chain instead of leaving ghosts');

  console.log(`RESULT ${checks} route checks passed`);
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
