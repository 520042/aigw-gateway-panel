import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

const root = new URL('../', import.meta.url);
const api = JSON.parse(await readFile(new URL('openapi.json', root), 'utf8'));
const schemas = api.components.schemas;
const rust = await readFile(new URL('crates/gateway-control/src/lib.rs', root), 'utf8');
// These files may be checked out with CRLF on Windows and LF elsewhere, and the
// structural tripwires below compare exact text. Normalise line endings first,
// or the same commit fails this gate on one platform and passes on another —
// which is worse than a plain failure, because nobody can reproduce it.
const lf = text => text.replace(/\r\n/g, '\n');
const domain = lf(await readFile(new URL('crates/gateway-domain/src/lib.rs', root), 'utf8'));
const pluginRust = lf(await readFile(new URL('crates/gateway-plugin-api/src/lib.rs', root), 'utf8'));
const methods = ['get', 'post', 'put', 'patch', 'delete'];
const routes = [...rust.matchAll(/\.route\(\s*"([^"]+)"\s*,([\s\S]*?)(?=\n\s*\.route(?:_layer)?\(|\n\s*\.layer\()/g)];
// Normalise every axum path parameter, not just `:id`. The first version only
// rewrote `:id`, so a route named `:name` compared as a literal string and the
// gate failed for a correct mount.
const normalisePath = path => path.replace(/:([A-Za-z_][A-Za-z0-9_]*)/g, '{$1}');
assert.deepEqual(routes.map(m => normalisePath(m[1])).sort(), Object.keys(api.paths).sort(), 'Mounted API paths drifted');
const operationIds = new Set();
for (const [, mountedPath, handlers] of routes) {
  const path = normalisePath(mountedPath);
  const item = api.paths[path];
  assert.deepEqual(methods.filter(method => new RegExp(`\\b${method}\\(`).test(handlers)), methods.filter(method => item[method]), `${path} methods drifted`);
  for (const method of methods.filter(method => item[method])) {
    const operation = item[method];
    assert.ok(operation.operationId, `${method} ${path} needs stable operationId`);
    assert.ok(!operationIds.has(operation.operationId), 'Duplicate operationId');
    operationIds.add(operation.operationId);
    assert.equal(operation.responses.default.content['application/json'].schema.$ref, '#/components/schemas/ErrorBody');
    // Browser-reached endpoints cannot carry the admin header: the provider
    // redirects the operator's browser here. They are listed explicitly so adding
    // one is a deliberate act rather than a quiet omission of `security`.
    //
    // Keyed by method, not just by path: `/subscriptions/login/{id}/callback` has
    // both shapes. Its GET is the provider's redirect (no header possible); its POST
    // is the console submitting the callback URL the operator pasted, which is an
    // ordinary authenticated call. Treating them alike either broke the console call
    // or left the redirect-only route demanding a header a browser cannot send.
    const browserReached = new Set([
      'GET /api/v1/subscriptions/oauth/callback',
      'GET /api/v1/subscriptions/login/{id}/callback',
      // A community page's frame: an iframe cannot send the admin header, and
      // these are not access-key calls either. The random token in the path is
      // what authorises them, and it is bound to one package and expires.
      'GET /pkg-page/{id}/{token}/_magpie/bridge.js',
      'GET /pkg-page/{id}/{token}/*path',
      'POST /pkg-page/{id}/{token}/read',
      // A page's own options: the same store the middleware reads. The frame
      // writes through its session token, which is bound to that package.
      'GET /pkg-page/{id}/{token}/options',
      'PUT /pkg-page/{id}/{token}/options',
    ]);
    const expected = browserReached.has(`${method.toUpperCase()} ${path}`) ? [] : [path.startsWith('/api/') ? { adminToken: [] } : { accessKey: [] }];
    assert.deepEqual(operation.security, expected, `${method} ${path} security`);
  }
}
assert.equal(api.components.securitySchemes.adminToken.name, 'X-Gateway-Admin');
assert.equal(api.components.securitySchemes.accessKey.scheme, 'bearer');
assert.match(api.info.description, /requires an admin token.*including on loopback/);
for (const path of ['/v1/chat/completions', '/api/v1/chat/completions', '/v1/messages', '/v1/responses']) {
  assert.equal(api.paths[path].post.responses['200'].headers['X-Gateway-Request-Id'].schema.type, 'string', `${path} request correlation header`);
}
for (const path of ['/v1/chat/completions', '/api/v1/chat/completions']) {
  const operation = api.paths[path].post;
  assert.equal(operation.requestBody.content['application/json'].schema.$ref, '#/components/schemas/ChatRequest');
  assert.match(operation.responses['200'].content['text/event-stream'].description, /without synthesizing \[DONE\]/);
}

function resolve(ref) {
  assert.match(ref, /^#\/components\/schemas\/[^/]+$/, 'Only local component schema refs are supported');
  const schema = schemas[ref.slice('#/components/schemas/'.length)];
  assert.notEqual(schema, undefined, `Unresolved ${ref}`);
  return schema;
}
function checkRefs(value) {
  if (!value || typeof value !== 'object') return;
  if ('$ref' in value) resolve(value.$ref);
  Object.values(value).forEach(checkRefs);
}
checkRefs(api);

// Deliberately a small structural assertion evaluator, NOT a general JSON Schema
// validator or a Rust/business-rule substitute. Fail closed on unknown keywords.
// Only the keywords below are implemented; annotations do not affect acceptance.
const annotations = new Set(['description', 'default', 'writeOnly']);
const keywords = new Set(['$ref', 'type', 'enum', 'const', 'properties', 'required', 'additionalProperties', 'items', 'minItems', 'maxItems', 'uniqueItems', 'minimum', 'maximum', 'minLength', 'maxLength', 'pattern', 'format', 'oneOf', 'anyOf']);
function checkSubset(schema) {
  if (typeof schema === 'boolean') return;
  assert.ok(schema && typeof schema === 'object' && !Array.isArray(schema));
  for (const key of Object.keys(schema)) assert.ok(keywords.has(key) || annotations.has(key), `Unsupported schema keyword: ${key}`);
  if (schema.$ref) resolve(schema.$ref);
  if (schema.format) assert.equal(schema.format, 'uri', 'Only URI format is implemented');
  for (const branch of [...(schema.oneOf ?? []), ...(schema.anyOf ?? [])]) checkSubset(branch);
  for (const child of Object.values(schema.properties ?? {})) checkSubset(child);
  if ('items' in schema) checkSubset(schema.items);
  if ('additionalProperties' in schema) checkSubset(schema.additionalProperties);
}
const equal = (a, b) => {
  try { assert.deepEqual(a, b); return true; } catch { return false; }
};
const isObject = value => value !== null && typeof value === 'object' && !Array.isArray(value);
function matchesType(value, type) {
  switch (type) {
    case 'null': return value === null;
    case 'object': return isObject(value);
    case 'array': return Array.isArray(value);
    case 'integer': return Number.isInteger(value);
    case 'number': return typeof value === 'number' && Number.isFinite(value);
    case 'string': return typeof value === 'string';
    case 'boolean': return typeof value === 'boolean';
    default: assert.fail(`Unsupported schema type: ${type}`);
  }
}
function matches(schema, value) {
  if (typeof schema === 'boolean') return schema;
  if (schema.$ref && !matches(resolve(schema.$ref), value)) return false;
  if (schema.type && ![schema.type].flat().some(type => matchesType(value, type))) return false;
  if (schema.enum && !schema.enum.some(option => equal(option, value))) return false;
  if ('const' in schema && !equal(schema.const, value)) return false;
  if (schema.oneOf && schema.oneOf.filter(branch => matches(branch, value)).length !== 1) return false;
  if (schema.anyOf && !schema.anyOf.some(branch => matches(branch, value))) return false;
  if (typeof value === 'number') {
    if ('minimum' in schema && value < schema.minimum) return false;
    if ('maximum' in schema && value > schema.maximum) return false;
  }
  if (typeof value === 'string') {
    const length = [...value].length;
    if ('minLength' in schema && length < schema.minLength) return false;
    if ('maxLength' in schema && length > schema.maxLength) return false;
    if (schema.pattern && !new RegExp(schema.pattern, 'u').test(value)) return false;
    if (schema.format === 'uri') { try { new URL(value); } catch { return false; } }
  }
  if (Array.isArray(value)) {
    if ('minItems' in schema && value.length < schema.minItems) return false;
    if ('maxItems' in schema && value.length > schema.maxItems) return false;
    if (schema.uniqueItems && value.some((item, i) => value.slice(0, i).some(previous => equal(item, previous)))) return false;
    if (schema.items !== undefined && !value.every(item => matches(schema.items, item))) return false;
  }
  if (isObject(value)) {
    if ((schema.required ?? []).some(key => !Object.hasOwn(value, key))) return false;
    for (const [key, child] of Object.entries(value)) {
      if (Object.hasOwn(schema.properties ?? {}, key)) {
        if (!matches(schema.properties[key], child)) return false;
      } else if (schema.additionalProperties !== undefined && !matches(schema.additionalProperties, child)) return false;
    }
  }
  return true;
}
Object.values(schemas).forEach(checkSubset);
assert.throws(() => checkSubset({ not: {} }), /Unsupported schema keyword/);
assert.equal(matches({ oneOf: [true, true] }, 1), false);
assert.equal(matches({ anyOf: [false, true] }, 1), true);
assert.equal(matches({ type: 'integer' }, 1.5), false);
assert.equal(matches({ type: 'object' }, null), false);
assert.equal(matches({ $ref: '#/components/schemas/ToolChoice' }, null), false);

// Focused source-shape tripwires, not a Rust parser. Fail if the simple struct
// layout changes so the contract must be reviewed against serde again.
for (const [struct, component] of Object.entries({ CanonicalRequest: 'ChatRequest', ChatMessage: 'ChatMessage', ToolDefinition: 'ToolDefinition', FunctionDefinition: 'FunctionDefinition', ToolCall: 'ToolCall', FunctionCall: 'FunctionCall', FunctionName: 'FunctionName', NamedToolChoice: 'NamedToolChoice' })) {
  const body = domain.match(new RegExp(`pub struct ${struct} \\{([\\s\\S]*?)\\n\\}`))?.[1];
  assert.ok(body, `Cannot find Rust ${struct}`);
  const fields = [...body.matchAll(/pub (?:r#)?(\w+):/g)].map(m => m[1]).sort();
  const properties = component === 'FunctionName' ? schemas.NamedToolChoice.properties.function.properties : schemas[component].properties;
  assert.deepEqual(Object.keys(properties).sort(), fields, `${struct} fields drifted`);
  assert.equal(component === 'FunctionName' ? schemas.NamedToolChoice.properties.function.additionalProperties : schemas[component].additionalProperties, false);
  assert.ok(domain.includes(`#[serde(deny_unknown_fields)]\npub struct ${struct} {`));
}
const fieldKind = pluginRust.match(/pub enum FieldKind \{([\s\S]*?)\n\}/)?.[1];
assert.ok(fieldKind);
assert.deepEqual([...fieldKind.matchAll(/^    (\w+)\s*(?:,|\{)/gm)].map(m => m[1].toLowerCase()), ['text', 'url', 'secret', 'number', 'boolean', 'select']);

let positives = 0;
let negatives = 0;
function example(component, value, expected, label) {
  assert.equal(matches(schemas[component], value), expected, `${component}: ${label}`);
  if (expected) positives++; else negatives++;
}
const accepts = (component, value, label) => example(component, value, true, label);
const rejects = (component, value, label) => example(component, value, false, label);
const chat = { model: 'm', messages: [{ role: 'user', content: 'hi' }] };
const definition = { type: 'function', function: { name: 'lookup', description: 'Lookup', strict: true, parameters: { type: 'object', properties: { city: { type: 'string', provider_keyword: 17 } }, additionalProperties: false, arbitrary_provider_keyword: { nested: [null, true] } } } };
const call = { id: 'call_1', type: 'function', function: { name: 'lookup', arguments: '{ "city": "北京" }' } };
const choice = { type: 'function', function: { name: 'lookup' } };
accepts('ChatRequest', chat, 'minimal text');
accepts('ChatRequest', { ...chat, max_tokens: null, temperature: null, tool_choice: 'none' }, 'nullable scalar options');
for (const mode of ['none', 'auto', 'required', choice]) accepts('ChatRequest', { ...chat, stream: true, tools: [definition], tool_choice: mode }, `choice ${JSON.stringify(mode)}`);
accepts('ToolDefinition', { type: 'function', function: { name: 'f' } }, 'optional definition fields absent');
for (const content of [{}, { content: null }, { content: 'checking' }]) {
  const assistant = { role: 'assistant', name: 'agent', tool_calls: [call], ...content };
  accepts('ChatRequest', { model: 'm', tools: [definition], messages: [chat.messages[0], assistant, { role: 'tool', tool_call_id: 'call_1', content: 'result' }, { role: 'assistant', content: 'done' }] }, `tool round trip ${JSON.stringify(content)}`);
  accepts('ChatRequest', { model: 'm', messages: [assistant] }, 'pending calls allowed at final assistant message');
}
for (const role of ['system', 'developer', 'user', 'assistant']) {
  accepts('ChatMessage', { role, name: 'agent', content: '' }, `${role} empty text`);
  rejects('ChatMessage', { role }, `${role} missing text`);
  rejects('ChatMessage', { role, content: null }, `${role} null text without calls`);
  rejects('ChatMessage', { role, content: 'hi', tool_call_id: 'call_1' }, `${role} misplaced call id`);
}
for (const field of ['tools', 'tool_choice', 'stream']) rejects('ChatRequest', { ...chat, [field]: null }, `${field} null`);
for (const field of ['name', 'tool_calls', 'tool_call_id']) rejects('ChatMessage', { role: 'assistant', content: 'hi', [field]: null }, `${field} null`);
for (const field of ['description', 'parameters', 'strict']) rejects('FunctionDefinition', { name: 'f', [field]: null }, `${field} null`);
for (const field of ['functions', 'function_call', 'parallel_tool_calls', 'response_format', 'unknown']) rejects('ChatRequest', { ...chat, [field]: false }, `unsupported ${field}`);
for (const [component, value] of [['ChatMessage', chat.messages[0]], ['ToolDefinition', definition], ['FunctionDefinition', definition.function], ['ToolCall', call], ['FunctionCall', call.function], ['NamedToolChoice', choice]]) rejects(component, { ...value, extra: true }, 'unknown transport field');
rejects('ToolChoice', { type: 'function', function: { name: 'lookup', extra: true } }, 'unknown function-name field');
for (const value of ['any', null, {}, { type: 'custom', function: { name: 'lookup' } }]) rejects('ToolChoice', value, 'invalid choice');
for (const value of [null, [], 'schema']) rejects('FunctionDefinition', { name: 'f', parameters: value }, 'parameters must be an object');
rejects('FunctionDefinition', { name: 'f', strict: 'true' }, 'strict must be boolean');
rejects('ToolDefinition', { ...definition, type: 'custom' }, 'only function tools');
rejects('ToolCall', { ...call, function: { name: 'lookup', arguments: {} } }, 'arguments must stay a string');
rejects('ToolCall', { type: 'function', function: call.function }, 'call id required');
rejects('ToolCall', { ...call, id: 'invalid id' }, 'call id syntax');
rejects('FunctionDefinition', { name: 'a'.repeat(65) }, 'name bound');
// A user turn may carry text and image references. Both shapes are accepted;
// the rest of the turn rules still apply.
const parts = [{ type: 'text', text: 'what is this?' }, { type: 'image_url', image_url: { url: 'https://example.invalid/a.png', detail: 'low' } }];
accepts('ChatMessage', { role: 'user', content: parts }, 'text and image parts');
accepts('ChatMessage', { role: 'user', content: [{ type: 'text', text: 'hi' }] }, 'text-only parts array');
accepts('ChatMessage', { role: 'user', content: [{ type: 'image_url', image_url: { url: 'data:image/png;base64,AAAA' } }] }, 'inline image part');
rejects('ChatMessage', { role: 'user', content: [] }, 'parts must be nonempty');
rejects('ChatMessage', { role: 'user', content: [{ type: 'audio', audio: { data: 'AAAA' } }] }, 'unknown part kind is rejected, never dropped');
rejects('ChatMessage', { role: 'user', content: [{ type: 'text', text: 'hi', extra: 1 }] }, 'part fields are closed');
rejects('ChatMessage', { role: 'user', content: [{ type: 'image_url', image_url: { url: 'https://example.invalid/a.png', detail: 'huge' } }] }, 'detail is a closed enum');
rejects('ChatMessage', { role: 'assistant', content: parts }, 'only a user turn may carry parts');
rejects('ChatMessage', { role: 'tool', content: parts, tool_call_id: 'c' }, 'a tool result is text');
rejects('ChatMessage', { role: 'function', content: 'hi' }, 'legacy function role');
rejects('ChatMessage', { role: 'user', content: 'hi', tool_calls: [call] }, 'only assistant may call tools');
rejects('ChatMessage', { role: 'assistant', tool_calls: [] }, 'nonempty calls required');
for (const value of [{ role: 'tool', content: 'result' }, { role: 'tool', content: null, tool_call_id: 'c' }, { role: 'tool', tool_call_id: 'c' }, { role: 'tool', content: 'result', tool_call_id: 'c', name: 'agent' }, { role: 'tool', content: 'result', tool_call_id: 'c', tool_calls: [call] }]) rejects('ChatMessage', value, 'invalid tool result shape');
for (const value of [{ ...chat, messages: [] }, { ...chat, tools: [] }, { ...chat, tools: Array(129).fill(definition) }, { ...chat, messages: Array(257).fill(chat.messages[0]) }, { ...chat, max_tokens: 0 }, { ...chat, max_tokens: 1.5 }, { ...chat, max_tokens: 4294967296 }, { ...chat, temperature: 2.1 }, { ...chat, stream: 'true' }, { messages: chat.messages }, { model: 'm' }]) rejects('ChatRequest', value, 'request bounds/required/type');

const plugin = { id: 'openai-compatible', version: '1.0.0', api_version: 1, name: 'OpenAI compatible', adapter_kind: 'openai_compatible', chat: true, streaming: true, tool_calling: true, built_in: true };
const localized = { default: 'API key', translations: { 'zh-CN': 'API 密钥' } };
const field = { id: 'api_key', label: localized, kind: 'secret', required: false, sensitive: true, binding: 'secret' };
const upcoming = ['name_i18n', 'description_i18n', 'auth_schema', 'source_schema', 'protocol_profile', 'runnable', 'unavailable_reason'];
for (const key of upcoming) {
  assert.ok(key in schemas.Plugin.properties, `Missing upcoming ${key}`);
  assert.ok(!schemas.Plugin.required.includes(key), `${key} must remain optional`);
}
accepts('Plugin', plugin, 'current summary with no upcoming fields');
accepts('Plugin', { ...plugin, name_i18n: localized, description_i18n: null, auth_schema: { fields: [field] }, source_schema: { fields: [{ id: 'private', label: localized, kind: 'boolean', binding: 'allow_private' }, { id: 'url', label: localized, kind: 'url', binding: 'base_url' }] }, protocol_profile: { chat_path: 'chat/completions', models_path: 'models', auth_placement: 'bearer' }, runnable: false, unavailable_reason: 'adapter_not_runnable' }, 'upcoming bounded summary');
for (const kind of ['text', 'url', 'secret', 'number', 'boolean', { select: { options: ['a', 'b'] } }]) accepts('FieldSchema', { ...field, kind }, 'actual serde FieldKind');
accepts('FieldSchema', { id: 'url', label: localized, kind: 'url' }, 'binding optional');
for (const kind of ['select', 'integer', { type: 'select', options: ['a'] }, { select: { options: ['a'], extra: 1 } }, { select: { options: [1] } }]) rejects('FieldSchema', { ...field, kind }, 'wrong FieldKind encoding');
for (const binding of ['credentials', 'api_key', null, {}]) rejects('FieldSchema', { ...field, binding }, 'only bounded host bindings');
rejects('FieldSchema', { ...field, credential_map: {} }, 'no arbitrary field/config map');
rejects('LocalizedText', { default: 'x', translations: { en: 1 } }, 'localized values must be strings');
const responseFields = { choices: '/data/results', content: '/parts/0/text', finish_reason: '/done', prompt_tokens: '/usage/in' };
const profile = { chat_path: 'chat', models_path: 'models', auth_placement: 'basic', request_fields: { model: null, fixed: {} }, response_fields: responseFields };
accepts('ProtocolProfile', profile, 'non-stream JSON response projection');
for (const bad of ['', '/', '//x', '$.text', '/a/*', '/a[0]', '/a~1b', '/a\n', '/a'.repeat(9), `/${'a'.repeat(256)}`]) {
  rejects('ResponseFieldMap', { ...responseFields, content: bad }, `invalid pointer ${JSON.stringify(bad)}`);
}
rejects('ResponseFieldMap', { choices: '/data', content: '/text' }, 'missing terminal slot');
rejects('ResponseFieldMap', { ...responseFields, error: '/failure' }, 'no error remapping');
for (const name of ['ProtocolProfile', 'ResponseFieldMap']) {
  const body = pluginRust.match(new RegExp(`pub struct ${name} \\{([\\s\\S]*?)\\n\\}`))?.[1];
  assert.ok(body, `Cannot find Rust ${name}`);
  assert.deepEqual(Object.keys(schemas[name].properties).sort(), [...body.matchAll(/pub (\w+):/g)].map(m => m[1]).sort(), `${name} fields drifted`);
}
rejects('ProtocolProfile', { chat_path: 'chat', models_path: 'models', host: 'elsewhere' }, 'profile cannot add a host');
rejects('Plugin', { ...plugin, runnable: 'yes' }, 'runnable type');

assert.ok(!('token' in schemas.AccessKey.properties));
const retirement = { legacy_present: true, legacy: { sources: 1, enabled_sources: 1, source_models: 2, source_accounts: 0, source_account_models: 0, source_adjustments: 0, verification_batches: 0, aliases: 0, alias_legacy_targets: 0, group_legacy_members: 0, free_legacy_members: 0, requests: 0 }, connections: { total: 1, enabled: 1, with_credential: 1, models: 2 }, accounts: { total: 0, bound_to_connections: 0, bound_to_legacy_sources: 0 } };
accepts('RetirementPreview', retirement, 'read-only counts');
rejects('RetirementPreview', { ...retirement, legacy: { ...retirement.legacy, credentials: 1 } }, 'no credential field in retirement preview');

// The PowerShell backup guard must name the schema this build writes. It drifted
// twice (13 vs 16, then 26 vs 27), and each time the same build refused to
// restore its own backup — a recovery path that cannot restore is worse than none.
const migrations = lf(await readFile(new URL('crates/gateway-storage/src/migrations.rs', root), 'utf8'));
const migrationCount = [...migrations.matchAll(/include_str!\("\.\.\/migrations\/[^"]+\.sql"\)/g)].length;
const backupScript = lf(await readFile(new URL('scripts/backup.ps1', root), 'utf8'));
const backupSchema = Number(/function Get-RequiredSchemaVersion[\s\S]*?return (\d+)/.exec(backupScript)?.[1]);
assert.equal(backupSchema, migrationCount, `scripts/backup.ps1 names schema ${backupSchema}, MIGRATIONS says ${migrationCount}`);

console.log(`PASS ${routes.length} API paths / ${operationIds.size} operations; ${positives} positive and ${negatives} negative structural examples; Rust field-shape tripwires; auth, SSE documentation and write-only secret assertions`);
console.log('Scope: structural schema subset only; no live backend, cross-message sequence, UTF-8 byte-limit, upstream capability or full JSON Schema validation.');
