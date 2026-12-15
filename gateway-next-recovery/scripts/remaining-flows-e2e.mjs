#!/usr/bin/env node
// Covers the write interactions not touched by the other suites:
//   model route save / delete, subscription delete, and the three authorization
//   windows that live behind the source picker (device, preset/oauth, password).
//
//   node scripts/remaining-flows-e2e.mjs --port 18815 --token <admin token> --shots <dir>
//
// The other suites were driven by what was easy to reach. This one is driven by the
// gaps: a route with a real (enabled) source, an account with a delete button, and
// every login kind the catalogue can open. Writes are intercepted at the API layer
// so nothing is created or removed from the operator's data.
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { randomBytes } from 'node:crypto';
import { connect } from 'node:net';

const args = new Map();
for (let i = 2; i < process.argv.length; i += 2) args.set(process.argv[i].replace(/^--/, ''), process.argv[i + 1] ?? 'true');
const port = Number(args.get('port') ?? 18815);
const token = args.get('token');
const shots = args.get('shots') ?? null;
if (!token) { console.error('Pass --token <admin token>.'); process.exit(2); }
if (shots) mkdirSync(shots, { recursive: true });

class Socket {
  constructor(url) {
    const { hostname, port: p, pathname } = new URL(url);
    this.key = randomBytes(16).toString('base64');
    this.socket = connect({ host: hostname, port: Number(p) });
    this.buffer = Buffer.alloc(0);
    this.frames = [];
    this.waiters = [];
    this.ready = new Promise((resolve, reject) => {
      this.socket.once('error', reject);
      this.socket.once('connect', () => this.socket.write(
        `GET ${pathname} HTTP/1.1\r\nHost: ${hostname}:${p}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n` +
        `Sec-WebSocket-Key: ${this.key}\r\nSec-WebSocket-Version: 13\r\n\r\n`));
      let handshake = '';
      const onData = chunk => {
        handshake += chunk.toString('latin1');
        const end = handshake.indexOf('\r\n\r\n');
        if (end < 0) return;
        this.socket.off('data', onData);
        if (!handshake.startsWith('HTTP/1.1 101')) return reject(new Error('upgrade refused'));
        const rest = Buffer.from(handshake.slice(end + 4), 'latin1');
        this.socket.on('data', data => this.onData(data));
        if (rest.length) this.onData(rest);
        resolve();
      };
      this.socket.on('data', onData);
      this.socket.on('error', err => this.waiters.splice(0).forEach(w => w.reject(err)));
      this.socket.on('close', () => this.waiters.splice(0).forEach(w => w.reject(new Error('closed'))));
    });
  }
  onData(chunk) {
    this.buffer = Buffer.concat([this.buffer, chunk]);
    while (this.buffer.length >= 2) {
      let len = this.buffer[1] & 0x7f;
      let offset = 2;
      if (len === 126) { if (this.buffer.length < 4) return; len = this.buffer.readUInt16BE(2); offset = 4; }
      else if (len === 127) { if (this.buffer.length < 10) return; len = Number(this.buffer.readBigUInt64BE(2)); offset = 10; }
      if (this.buffer.length < offset + len) return;
      const payload = this.buffer.subarray(offset, offset + len);
      this.buffer = this.buffer.subarray(offset + len);
      const waiter = this.waiters.shift();
      if (waiter) waiter.resolve(payload.toString('utf8'));
      else this.frames.push(payload.toString('utf8'));
    }
  }
  send(text) {
    const payload = Buffer.from(text, 'utf8');
    const mask = randomBytes(4);
    let header;
    if (payload.length < 126) header = Buffer.from([0x81, 0x80 | payload.length]);
    else if (payload.length < 65536) { header = Buffer.alloc(4); header[0] = 0x81; header[1] = 0x80 | 126; header.writeUInt16BE(payload.length, 2); }
    else { header = Buffer.alloc(10); header[0] = 0x81; header[1] = 0x80 | 127; header.writeBigUInt64BE(BigInt(payload.length), 2); }
    const masked = Buffer.from(payload);
    for (let i = 0; i < masked.length; i++) masked[i] ^= mask[i % 4];
    this.socket.write(Buffer.concat([header, mask, masked]));
  }
  next() {
    if (this.frames.length) return Promise.resolve(this.frames.shift());
    return new Promise((resolve, reject) => this.waiters.push({ resolve, reject }));
  }
  close() { this.socket.destroy(); }
}

function findChrome() {
  const candidates = [
    'C:/Program Files/Google/Chrome/Application/chrome.exe',
    'C:/Program Files (x86)/Google/Chrome/Application/chrome.exe',
    'C:/Program Files/Microsoft/Edge/Application/msedge.exe',
    '/usr/bin/google-chrome', '/usr/bin/chromium', '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  ];
  const found = candidates.find(candidate => existsSync(candidate));
  if (!found) throw new Error('Chrome or Edge is required.');
  return found;
}

const debugPort = 9222 + (process.pid % 200);
const profile = `${process.env.TEMP ?? '/tmp'}/remaining-flows-${process.pid}`;
const chrome = spawn(findChrome(), [
  '--headless=new', `--remote-debugging-port=${debugPort}`, '--no-first-run', '--no-default-browser-check',
  '--disable-gpu', `--user-data-dir=${profile}`, '--window-size=1440,900', 'about:blank',
], { stdio: 'ignore' });
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

async function browserEndpoint() {
  for (let attempt = 0; attempt < 40; attempt++) {
    try {
      const list = await (await fetch(`http://127.0.0.1:${debugPort}/json/list`)).json();
      const page = list.find(entry => entry.type === 'page');
      if (page?.webSocketDebuggerUrl) return page.webSocketDebuggerUrl;
    } catch { /* still starting */ }
    await sleep(250);
  }
  throw new Error('headless Chrome did not expose a page target');
}

const ws = new Socket(await browserEndpoint());
await ws.ready;
let seq = 0;
const waiting = new Map();
let onEvent = () => {};
ws.frames.length = 0;
(async () => {
  for (;;) {
    const raw = await ws.next().catch(() => null);
    if (raw === null) return;
    let message;
    try { message = JSON.parse(raw); } catch { continue; }
    if (message.id && waiting.has(message.id)) {
      const { resolve, reject } = waiting.get(message.id);
      waiting.delete(message.id);
      message.error ? reject(new Error(JSON.stringify(message.error))) : resolve(message.result);
      continue;
    }
    if (message.method) onEvent(message);
  }
})();
const send = (method, params = {}) => new Promise((resolve, reject) => {
  const id = ++seq;
  waiting.set(id, { resolve, reject });
  ws.send(JSON.stringify({ id, method, params }));
});
const evaluate = async expression => {
  const result = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
  if (result.exceptionDetails) throw new Error(result.exceptionDetails.text);
  return result.result.value;
};

let failures = 0;
const fail = message => { console.log(`  FAIL ${message}`); failures++; };
const pass = message => console.log(`  ok   ${message}`);
async function shoot(name) {
  if (!shots) return;
  const { data } = await send('Page.captureScreenshot', { format: 'png' });
  writeFileSync(`${shots}/${name}.png`, Buffer.from(data, 'base64'));
}
async function click(selector) {
  const found = await evaluate(`(() => {
    const el = document.querySelector(${JSON.stringify(selector)});
    if (!el) return false;
    el.scrollIntoView({ block: 'center', behavior: 'instant' });
    return true;
  })()`);
  if (!found) return false;
  await sleep(120);
  const box = await evaluate(`(() => {
    const el = document.querySelector(${JSON.stringify(selector)});
    if (!el) return null;
    const r = el.getBoundingClientRect();
    return { x: Math.round(r.left + r.width / 2), y: Math.round(r.top + r.height / 2), w: Math.round(r.width), h: Math.round(r.height) };
  })()`);
  if (!box || box.w < 2 || box.h < 2) return false;
  await send('Input.dispatchMouseEvent', { type: 'mousePressed', x: box.x, y: box.y, button: 'left', clickCount: 1 });
  await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: box.x, y: box.y, button: 'left', clickCount: 1 });
  return true;
}
async function type(selector, text) {
  if (!await click(selector)) return false;
  await sleep(100);
  await send('Input.insertText', { text });
  await sleep(120);
  return true;
}
const exists = selector => evaluate(`Boolean(document.querySelector(${JSON.stringify(selector)}))`);
const valueOf = selector => evaluate(`document.querySelector(${JSON.stringify(selector)})?.value ?? null`);

// ── Interception: feed the UI a realistic enabled source and fake write results ──
const seen = [];
const routeList = [];
const accountList = [];
const ENTRY = {
  id: 'src_e2e', name: 'E2E 源', base_url: 'https://example.invalid/v1', plugin_id: 'openai-compatible',
  provider_id: null, enabled: true, allow_private: false, is_demo: false,
  models: ['e2e-model'], has_secret: true, status: 'untested', last_error: null, updated_at: Date.now(),
};
onEvent = message => {
  // A route/account delete goes through window.confirm. A headless page has nobody
  // to answer it, so the click waits forever. Accept it the way an operator clicking
  // OK does; this is not suppressing a failure, the delete still reaches the API.
  if (message.method === 'Page.javascriptDialogOpening') {
    void send('Page.handleJavaScriptDialog', { accept: true }).catch(() => {});
    return;
  }
  if (message.method !== 'Fetch.requestPaused') return;
  const { requestId, request } = message.params;
  const url = new URL(request.url);
  const path = url.pathname;
  const method = request.method;
  let status = 200;
  let body;
  if (method === 'GET' && path === '/api/v1/sources') body = [ENTRY];
  else if (method === 'GET' && path === '/api/v1/routes') body = routeList;
  else if (method === 'GET' && path === '/api/v1/subscriptions') body = accountList;
  else if (method === 'PUT' && path === '/api/v1/routes') {
    seen.push({ kind: 'route-save', body: JSON.parse(request.postData ?? '{}') });
    body = { alias: 'e2e', source_id: 'src_e2e', model: 'e2e-model', targets: [] };
  } else if (method === 'DELETE' && path.startsWith('/api/v1/routes/')) {
    const alias = decodeURIComponent(path.split('/').pop());
    seen.push({ kind: 'route-delete', alias });
    const index = routeList.findIndex(entry => entry.alias === alias);
    if (index >= 0) routeList.splice(index, 1);
    body = { deleted: true };
  } else if (method === 'DELETE' && path.startsWith('/api/v1/subscriptions/')
             && !path.includes('/refresh')) {
    const id = decodeURIComponent(path.split('/').pop());
    seen.push({ kind: 'subscription-delete', id });
    const index = accountList.findIndex(entry => entry.id === id);
    if (index >= 0) accountList.splice(index, 1);
    body = { deleted: true };
  } else if (method === 'GET' && path === '/api/v1/providers') {
    // The real catalogue, so the three login kinds can be opened by their ids.
    void send('Fetch.continueRequest', { requestId }).catch(() => {});
    return;
  } else {
    void send('Fetch.continueRequest', { requestId }).catch(() => {});
    return;
  }
  void send('Fetch.fulfillRequest', {
    requestId,
    responseCode: status,
    responseHeaders: [{ name: 'content-type', value: 'application/json' }],
    body: Buffer.from(JSON.stringify(body)).toString('base64'),
  }).catch(() => {});
};

await send('Page.enable');
await send('Runtime.enable');
await send('Fetch.enable', { patterns: [{ urlPattern: '*/api/v1/*' }] });
await send('Emulation.setDeviceMetricsOverride', { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/` });
await sleep(1000);
for (let attempt = 0; attempt < 10; attempt++) {
  try {
    await evaluate(`sessionStorage.setItem('gateway.console.admin', ${JSON.stringify(token)}); localStorage.setItem('gateway.console.theme','dark');`);
    break;
  } catch { await sleep(200); }
}
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/?f=1#sources` });
for (let attempt = 0; attempt < 30; attempt++) {
  if (await exists('[data-testid="route-toggle"]')) break;
  await sleep(250);
}

// ── 1. Model route: save and delete ──────────────────────────────────────────
console.log('model route');
if (!await exists('[data-testid="route-toggle"]')) {
  fail('the route panel is not on the model groups page');
} else {
  await click('[data-testid="route-toggle"]');
  await sleep(500);
  const expanded = await evaluate(`document.querySelector('[data-testid="route-toggle"]').getAttribute('aria-expanded')`);
  expanded === 'true' ? pass('the route panel expands') : fail('the route panel stayed folded');
  await shoot('30-route-open');

  const gated = await evaluate(`document.querySelector('[data-testid="route-save"]').disabled`);
  gated ? pass('save is disabled with an empty form') : fail('save was enabled on an empty form');
  await type('[data-testid="route-alias"]', 'e2e');
  await evaluate(`(() => {
    const select = document.querySelector('[data-testid="route-source"]');
    const option = [...select.options].find(o => o.value === 'src_e2e');
    if (!option) return false;
    select.value = option.value;
    select.dispatchEvent(new Event('change', { bubbles: true }));
    return true;
  })()`);
  await sleep(300);
  await evaluate(`(() => {
    const select = document.querySelector('[data-testid="route-model"]');
    const option = [...select.options].find(o => o.value === 'e2e-model');
    if (!option) return false;
    select.value = option.value;
    select.dispatchEvent(new Event('change', { bubbles: true }));
    return true;
  })()`);
  await sleep(250);
  const enabled = await evaluate(`!document.querySelector('[data-testid="route-save"]').disabled`);
  enabled ? pass('save enables once alias, source and model are chosen') : fail('save stayed disabled with a complete form');
  await shoot('31-route-filled');
  // The button sits at the bottom of a long page. Measure before clicking: a
  // scroll that has not finished yet sends the click to the element that used to
  // be there, and the form then looks filled but does nothing.
  for (let attempt = 0; attempt < 10; attempt++) {
    const inView = await evaluate(`(() => {
      const el = document.querySelector('[data-testid="route-save"]');
      if (!el) return false;
      const r = el.getBoundingClientRect();
      return r.top >= 0 && r.bottom <= window.innerHeight;
    })()`);
    if (inView) break;
    await evaluate(`document.querySelector('[data-testid="route-save"]')?.scrollIntoView({block:'center'})`);
    await sleep(200);
  }
  const boxBefore = await evaluate(`(() => {
    const r = document.querySelector('[data-testid="route-save"]').getBoundingClientRect();
    return { x: Math.round(r.left + r.width/2), y: Math.round(r.top + r.height/2), h: Math.round(r.height), vh: window.innerHeight };
  })()`);
  const beforeClick = await evaluate(`(() => {
    const btn = document.querySelector('[data-testid="route-save"]');
    return { disabled: btn.disabled, alias: document.querySelector('[data-testid="route-alias"]').value,
             source: document.querySelector('[data-testid="route-source"]').value,
             model: document.querySelector('[data-testid="route-model"]').value };
  })()`);
  console.log(`     before click: ${JSON.stringify(beforeClick)}`);
  await click('[data-testid="route-save"]');
  await sleep(900);
  const afterClick = await evaluate(`(() => {
    const err = document.querySelector('[data-testid="route-panel"] [role="alert"]');
    return { alert: err ? err.textContent : null, alias: document.querySelector('[data-testid="route-alias"]').value };
  })()`);
  console.log(`     after click: ${JSON.stringify(afterClick)}`);
  const saved = seen.find(item => item.kind === 'route-save');
  if (!saved) console.log(`     (save button was at ${JSON.stringify(boxBefore)})`);
  if (!saved) fail('no route-save request reached the API');
  else {
    saved.body.alias === 'e2e' && saved.body.source_id === 'src_e2e' && saved.body.model === 'e2e-model'
      ? pass('the whole route was sent, not a partial form')
      : fail(`wrong route body: ${JSON.stringify(saved.body)}`);
  }
  // A second route with the same alias must not be silently accepted by the UI;
  // the gate is that the form clears after a successful save.
  const cleared = await valueOf('[data-testid="route-alias"]');
  cleared === '' ? pass('the form clears after a successful save') : fail(`alias still holds ${JSON.stringify(cleared)}`);
}

// ── 2. Route delete ──────────────────────────────────────────────────────────
// The form sends the route through an intercepted PUT, so the real store never
// learns about it. Feed it back through the mocked GET to make the row appear, then
// confirm the UI's delete control issues the right request.
console.log('route delete');
routeList.push({ alias: 'e2e', source_id: 'src_e2e', model: 'e2e-model', targets: [] });
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/?f=2#sources` });
for (let attempt = 0; attempt < 25; attempt++) {
  if (await exists('[data-testid="route-toggle"]')) break;
  await sleep(250);
}
await click('[data-testid="route-toggle"]');
await sleep(600);
const rowText = await evaluate(`document.querySelector('[data-testid="route-panel"]')?.innerText ?? ''`);
rowText.includes('e2e') ? pass('the saved route appears as a row') : fail('the saved route row is missing');
const delButton = `[data-testid="route-panel"] .icon-button.button-danger, [data-testid="route-panel"] button[aria-label*="删除"]`;
const hasDelete = await exists(delButton);
hasDelete ? pass('the row offers a delete control') : fail('no delete control on the route row');
if (hasDelete) {
  await evaluate(`(() => {
    const btn = document.querySelector('${delButton}');
    if (btn) btn.click();
    return true;
  })()`);
  await sleep(900);
  const deleted = seen.find(item => item.kind === 'route-delete');
  deleted?.alias === 'e2e'
    ? pass('the delete request carried the right alias')
    : fail(`wrong delete: ${JSON.stringify(deleted)}`);
}
await shoot('32-route-delete');

// ── 3. Subscription delete (not reachable — see below) ────────────────────────
// Subscriptions.tsx has a delete control and tests, but no route mounts it: the
// product decision recorded in navLabels.test.ts is that accounts are governed
// elsewhere. Until that decision is revisited, driving a delete button here would
// measure a page an operator can never open. Skipped on purpose, not forgotten.
// The account list used to be unreachable: Subscriptions.tsx had no route and a
// navLabels test forbade restoring one. It is now mounted in a drawer opened from
// the grant panel, so it stays out of the default render (where its queries broke
// unrelated tests) while still being reachable by an operator.
console.log('account governance drawer');
accountList.push({ id: 'sub_e2e', platform: 'web-glm', name: 'E2E 账号', status: 'active', expires_at: null,
  last_refresh_at: null, last_refresh_error: null, linked_sources: 0, linked_source_ids: [],
  created_at: Date.now(), updated_at: Date.now() });
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/?f=3#sources` });
for (let attempt = 0; attempt < 25; attempt++) {
  if (await exists('[data-testid="grant-manage"]')) break;
  await sleep(200);
}
const manage = await exists('[data-testid="grant-manage"]');
manage ? pass('the grant panel offers account governance') : fail('no way to reach the account list');
if (manage) {
  await click('[data-testid="grant-manage"]');
  await sleep(600);
  const opened = await exists('[data-testid="account-governance-drawer"]');
  opened ? pass('the governance drawer opens') : fail('the governance drawer did not open');
  const row = await exists('[data-testid="subscription-sub_e2e"]');
  row ? pass('the existing account is visible for renewal and deletion') : fail('the account row is missing');
  if (row) {
    await evaluate(`(() => {
      const btn = document.querySelector('[data-testid="subscription-sub_e2e"] button.button-danger');
      if (!btn) return false;
      btn.click();
      return true;
    })()`);
    await sleep(900);
    const deleted = seen.find(item => item.kind === 'subscription-delete');
    deleted?.id === 'sub_e2e'
      ? pass('account delete reaches the API with the right id')
      : fail(`wrong account delete: ${JSON.stringify(deleted)}`);
  }
}

// ── 4. Three authorization windows still open ───────────────────────────────
console.log('authorization windows');
const LOGIN_CASES = [
  ['device', 'client', 'cline', 'login-device'],
  ['preset/oauth', 'sub', 'sub-claude', 'login-preset'],
  ['password', 'client', 'apk-loomy', 'login-password-form'],
];
for (const [label, group, provider, expected] of LOGIN_CASES) {
  await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/?f=${provider}#sources` });
  for (let attempt = 0; attempt < 25; attempt++) {
    if (await exists('[data-testid="source-add"]')) break;
    await sleep(200);
  }
  await click('[data-testid="source-add"]');
  await sleep(400);
  await click(`[data-testid="drawer-group-${group}"]`);
  await sleep(400);
  let item = await exists(`[data-testid="drawer-provider-${provider}"]`);
  if (!item) {
    await evaluate(`document.querySelector('[data-testid="drawer-show-all"]')?.click()`);
    await sleep(400);
    item = await exists(`[data-testid="drawer-provider-${provider}"]`);
  }
  if (!item) { fail(`${label}: ${provider} missing from ${group}`); continue; }
  await click(`[data-testid="drawer-provider-${provider}"]`);
  let opened = false;
  for (let attempt = 0; attempt < 25; attempt++) {
    opened = await exists(`[data-testid="${expected}"]`);
    if (opened) break;
    await sleep(200);
  }
  opened ? pass(`${label}: the ${expected} step opens`) : fail(`${label}: ${expected} never appeared`);
  await shoot(`34-${provider}`);
}

// ── Viewports: the governance drawer on a phone ─────────────────────────────
// A phone is exactly where an operator checks why an account stopped working. A
// drawer that opens but clips the pool controls is not usable.
console.log('account governance viewports');
// The delete case above removed the probe account from the mocked store; the
// viewport checks need their own row, or they would measure an empty list.
if (!accountList.some(entry => entry.id === 'sub_e2e')) {
  accountList.push({ id: 'sub_e2e', platform: 'web-glm', name: 'E2E 账号', status: 'active', expires_at: null,
    last_refresh_at: null, last_refresh_error: null, linked_sources: 0, linked_source_ids: [],
    created_at: Date.now(), updated_at: Date.now() });
}
for (const [name, width, height, mobile] of [['phone', 390, 844, true], ['tablet', 800, 1000, true], ['desktop', 1440, 900, false]]) {
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile, screenOrientation: { angle: 0, type: 'portraitPrimary' } });
  await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/?vp=${name}#sources` });
  for (let attempt = 0; attempt < 25; attempt++) {
    if (await exists('[data-testid="grant-manage"]')) break;
    await sleep(200);
  }
  await click('[data-testid="grant-manage"]');
  await sleep(500);
  const state = await evaluate(`(() => {
    const drawer = document.querySelector('[data-testid="account-governance-drawer"]');
    const row = document.querySelector('[data-testid="subscription-sub_e2e"]');
    if (!drawer || !row) return null;
    const d = drawer.getBoundingClientRect();
    const r = row.getBoundingClientRect();
    const input = row.querySelector('.check-label input');
    const ir = input?.getBoundingClientRect();
    return {
      drawerWidth: Math.round(d.width),
      rowWidth: Math.round(r.width),
      overflow: d.right > document.documentElement.clientWidth + 1 || d.left < -1,
      inputVisible: Boolean(ir && ir.width > 4 && ir.right <= window.innerWidth + 1),
    };
  })()`);
  if (!state) { fail(`${name}: the governance drawer did not render`); continue; }
  const problems = [];
  if (state.overflow) problems.push('the drawer overflows the viewport');
  if (!state.inputVisible) problems.push('the pool checkbox is not usable');
  problems.length
    ? fail(`${name}: ${problems.join(', ')}`)
    : pass(`${name}: drawer ${state.drawerWidth}px, row ${state.rowWidth}px, no overflow`);
}

console.log(`\n${failures === 0 ? 'PASS' : 'FAIL'}: ${failures} failed assertion(s)`);
if (shots) console.log(`screenshots: ${shots}`);
chrome.kill();
ws.close();
process.exit(failures ? 1 : 0);
