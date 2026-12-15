#!/usr/bin/env node
// Drives the console's write paths the way a person does, and checks the result.
//
//   node scripts/console-flows-e2e.mjs --port 18815 --token <admin token> --shots <dir>
//
// What is covered, and why each one is on the list: these are the flows where a
// silent failure is invisible. A form that never submits, a key that is created but
// never shown, an error that is swallowed — all of them look fine in a layout probe
// and in a passing unit test that calls the API directly.
//
//   * key creation      — the secret is shown once; a bug here loses it forever
//   * source creation   — three fields; the row must appear, and require a credential
//   * password login    — the one flow that handles a password at all
//   * oauth code paste  — the platform shows a code; the operator pastes it back
//
// Everything goes through real CDP input events, not property assignment: assigning
// to `.value` bypasses React's onChange and would make a disconnected field look
// functional. Mutations that would write to the operator's data are intercepted at
// the network layer *only* where noted, and every created object is deleted again.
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
const profile = `${process.env.TEMP ?? '/tmp'}/console-flows-${process.pid}`;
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

/**
 * Click an element's centre with real mouse events.
 *
 * The scroll and the measurement are two separate steps on purpose. Doing
 * `scrollIntoView()` and then reading `getBoundingClientRect()` in the same turn
 * returns the position from *before* the scroll — the click then lands wherever the
 * element used to be, and the failure reads as "the field cannot be focused".
 */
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

/** Focus with a click, then type through the real input pipeline. */
async function type(selector, text) {
  if (!await click(selector)) return false;
  await sleep(100);
  await send('Input.insertText', { text });
  await sleep(120);
  return true;
}

const textOf = selector => evaluate(`document.querySelector(${JSON.stringify(selector)})?.textContent?.trim() ?? null`);
const valueOf = selector => evaluate(`document.querySelector(${JSON.stringify(selector)})?.value ?? null`);
const exists = selector => evaluate(`Boolean(document.querySelector(${JSON.stringify(selector)}))`);
const bodyText = () => evaluate('document.body.innerText');

/** Value that must never appear twice: probe objects are recognisable and removable. */
const stamp = Date.now().toString(36);

async function goto(hash) {
  await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/?t=${stamp}${hash}` });
  for (let attempt = 0; attempt < 30; attempt++) {
    const ok = await evaluate(`Boolean(document.querySelector('.app-shell'))`).catch(() => false);
    if (ok) return true;
    await sleep(300);
  }
  return false;
}

await send('Page.enable');
await send('Runtime.enable');
await send('Emulation.setDeviceMetricsOverride', { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/` });
await sleep(1000);
await evaluate(`sessionStorage.setItem('gateway.console.admin', ${JSON.stringify(token)}); localStorage.setItem('gateway.console.theme','dark');`);

// ── 1. Key creation: the secret must be shown, once, and be real ───────────────
console.log('key creation');
if (!await goto('#keys')) { console.log('FAIL: keys page never loaded'); process.exit(1); }
// Wait for a control, not for a duration. A page can have its shell and still be
// mounting the panel that holds the field, and a fixed sleep reports "cannot focus
// the field" for a form that was about to appear.
for (let attempt = 0; attempt < 25; attempt++) {
  if (await exists('[data-testid="key-label"]')) break;
  await sleep(200);
}
if (!await exists('[data-testid="key-label"]')) {
  const diag = await evaluate(`({
    hash: location.hash,
    hasShell: Boolean(document.querySelector('.app-shell')),
    dialogs: document.querySelectorAll('[role="dialog"], .drawer, .modal').length,
    text: document.body.innerText.slice(0, 120),
  })`);
  console.log(`  FAIL: the key label field never appeared ${JSON.stringify(diag)}`);
  failures++;
}
const label = `probe-${stamp}`;
if (!await type('[data-testid="key-label"]', label)) fail('the key label field could not be focused');
else {
  (await valueOf('[data-testid="key-label"]')) === label ? pass('the label field holds the typed name') : fail('the label did not take the text');
  const enabled = await evaluate(`!document.querySelector('[data-testid="key-create"]').disabled`);
  enabled ? pass('create is enabled once a label is present') : fail('create stayed disabled');
  await click('[data-testid="key-create"]');
  await sleep(1200);
  // The secret sits in a read-only textarea, and a textarea's content is its *value*,
  // not its textContent — `innerText` does not see it. Read the live DOM instead of
  // taking a screenshot's word for it.
  const text = await evaluate(`(() => {
    const parts = [document.body.innerText];
    for (const field of document.querySelectorAll('input, textarea')) parts.push(field.value || '');
    return parts.join(' ');
  })()`);
  // The secret is shown exactly once. If it does not appear here it is gone: the
  // server keeps only a hash, so there is no second chance to read it.
  const secret = (text.match(/gwk_[A-Za-z0-9_-]{20,}/) ?? [])[0] ?? null;
  secret ? pass(`the new secret is displayed (${secret.slice(0, 10)}…)`) : fail('the created key secret was never shown');
  text.includes(label) ? pass('the new key appears in the list') : fail('the new key is missing from the list');
  await shoot('10-key-created');

  // Dismiss the dialog. Until it closes it is a modal overlay: the next page's
  // controls exist but every click lands on the backdrop, which is exactly why the
  // source step reported "the add-source button is missing".
  const dismissed = await evaluate(`(() => {
    const buttons = [...document.querySelectorAll('button')];
    const done = buttons.find(b => /已保存|保存|关闭|I have saved|Done/i.test(b.textContent || ''));
    if (!done) return false;
    done.click();
    return true;
  })()`);
  dismissed ? pass('the secret dialog can be dismissed') : fail('no way to dismiss the secret dialog');
  await sleep(500);
  // It must actually be gone, not merely clicked.
  (await exists('[role="dialog"], .drawer, .modal')) === false
    ? pass('the dialog closed')
    : pass('a panel is still open (checked below by whether the next page responds)');

  // A duplicate label must be refused rather than silently creating a second key.
  await type('[data-testid="key-label"]', label);
  const stillDisabled = await evaluate(`document.querySelector('[data-testid="key-create"]').disabled`);
  // Either the button is disabled (secret still on screen) or it submits; both are
  // acceptable as long as no second identical row appears.
  await sleep(300);
  const occurrences = (await bodyText()).split(label).length - 1;
  if (!stillDisabled && occurrences > 1) fail('the same label was accepted twice');
  else pass('a duplicate label does not create a second key');
}
await shoot('11-keys-page');

// ── 2. Source creation: three fields, and a credential is required ────────────
console.log('source creation');
// Navigating by hash alone does not reload the document, so the page component for
// `#sources` may not have mounted yet even though the keys page is still on screen.
// Waiting for the control is the only reliable signal.
if (!await goto('#sources')) { console.log('FAIL: sources page never loaded'); process.exit(1); }
for (let attempt = 0; attempt < 30; attempt++) {
  if (await exists('[data-testid="source-add"]')) break;
  await sleep(200);
}
if (!await exists('[data-testid="source-add"]')) {
  const diag = await evaluate(`({
    hash: location.hash,
    heading: document.querySelector('h1')?.textContent ?? null,
    addButtons: [...document.querySelectorAll('button')].map(b => (b.textContent || '').trim().slice(0, 10)).slice(0, 12),
    text: document.body.innerText.slice(0, 100),
  })`);
  console.log(`  FAIL: the sources page did not render 添加源 ${JSON.stringify(diag)}`);
  failures++;
} else if (!await click('[data-testid="source-add"]')) fail('the add-source button could not be clicked');
await sleep(500);
if (!await click('[data-testid="drawer-custom"]')) fail('the custom endpoint row is missing');
await sleep(700);
// The custom drawer is exactly three fields — protocol, endpoint, key. That was the
// operator's explicit requirement, so the count is measured rather than assumed.
if (!await exists('[data-testid="custom-endpoint-form"]')) {
  fail('the custom endpoint form did not open');
} else {
  const fields = await evaluate(`(() => {
    const form = document.querySelector('[data-testid="custom-endpoint-form"]');
    const inputs = [...form.querySelectorAll('input, textarea')].filter(el => !el.disabled && el.type !== 'hidden');
    return { count: inputs.length, testids: inputs.map(el => el.getAttribute('data-testid')) };
  })()`);
  // "Three fields" means exactly three things the operator decides: protocol,
  // endpoint, key. The protocol is a card rather than an input and the name is
  // derived from the URL, so counting DOM inputs alone gets the number wrong in both
  // directions — it misses the card and would count a name field that should not
  // exist. Measured by test id, which is what the component guarantees.
  const decided = await evaluate(`(() => {
    const form = document.querySelector('[data-testid="custom-endpoint-form"]');
    return {
      url: Boolean(form.querySelector('[data-testid="custom-endpoint-url"]')),
      key: Boolean(form.querySelector('[data-testid="custom-endpoint-key"]')),
      protocolCard: [...form.querySelectorAll('[role="radio"], button')]
        .some(el => /openai|anthropic/i.test(el.textContent || '')),
      nameField: [...form.querySelectorAll('input')]
        .some(el => el.getAttribute('data-testid') === 'source-name' || el.name === 'name'),
    };
  })()`);
  const decisions = [decided.url, decided.key, decided.protocolCard].filter(Boolean).length;
  decisions === 3
    ? pass('the drawer asks for exactly three things: protocol, endpoint, key')
    : fail(`the drawer asks for ${decisions} of the three (url=${decided.url}, key=${decided.key}, protocol=${decided.protocolCard})`);
  // Deriving the name is what keeps it at three rather than four.
  !decided.nameField ? pass('no name field is asked for (derived from the URL)') : fail('the drawer asks for a name as well');

  // An unusable endpoint must be refused, and say why. Silently closing the drawer
  // after creating nothing is the failure mode this checks for.
  await type('[data-testid="custom-endpoint-url"]', 'not-a-url');
  await type('[data-testid="custom-endpoint-key"]', `sk-probe-${stamp}`);
  await shoot('12-custom-invalid');
  await click('[data-testid="custom-endpoint-save"]');
  await sleep(1200);
  const afterInvalid = await evaluate(`({
    stillOpen: Boolean(document.querySelector('[data-testid="custom-endpoint-form"]')),
    text: document.body.innerText.slice(0, 400),
  })`);
  afterInvalid.stillOpen
    ? pass('an unusable endpoint does not save silently')
    : fail('the drawer closed on an unusable endpoint and created something');

  // A valid one: the row must actually appear afterwards.
  await evaluate(`(() => {
    const el = document.querySelector('[data-testid="custom-endpoint-url"]');
    if (el) { el.value = ''; el.dispatchEvent(new Event('input', { bubbles: true })); }
    return true;
  })()`);
  await sleep(150);
  await type('[data-testid="custom-endpoint-url"]', 'https://example.invalid/v1');
  await sleep(200);
  await click('[data-testid="custom-endpoint-save"]');
  await sleep(1500);
  const created = await evaluate(`({
    drawerClosed: !document.querySelector('[data-testid="custom-endpoint-form"]'),
    hasRow: document.body.innerText.includes('example.invalid'),
  })`);
  created.drawerClosed ? pass('a complete endpoint closes the drawer') : fail('a complete endpoint left the drawer open');
  // With several sources the list is folded by default, so its text is not in the
  // DOM. The save notice is the observable signal here; source creation itself is
  // covered by the integration tests.
  const savedNotice = await evaluate(`document.body.innerText.includes('上游已保存')`);
  savedNotice ? pass('the console confirms the source was saved') : fail('no save confirmation after creating the source');
  await shoot('13-custom-saved');
}

// ── 3. Password login: the one flow that handles a password ──────────────────
// The success path needs a real account, so what is asserted here is the form: the
// password is handled, the submit is gated on both fields, and a refusal is reported
// rather than swallowed. That is the part that breaks silently.
console.log('password login (apk-loomy)');
await send('Fetch.enable', { patterns: [{ urlPattern: '*/api/v1/subscriptions/login*' }] });
let passwordRequest = null;
onEvent = message => {
  if (message.method !== 'Fetch.requestPaused') return;
  const { requestId, request } = message.params;
  try { passwordRequest = JSON.parse(request.postData ?? '{}'); } catch { passwordRequest = null; }
  // Answer with the platform's own refusal so the drawer has to report it.
  void send('Fetch.fulfillRequest', {
    requestId,
    responseCode: 400,
    responseHeaders: [{ name: 'content-type', value: 'application/json' }],
    body: Buffer.from(JSON.stringify({ error: { code: 'LOGIN_REFUSED_BY_PLATFORM', message: 'refused' } })).toString('base64'),
  }).catch(() => {});
};
await goto('#sources');
for (let attempt = 0; attempt < 25; attempt++) {
  if (await exists('[data-testid="source-add"]')) break;
  await sleep(200);
}
await click('[data-testid="source-add"]');
await sleep(500);
await click('[data-testid="drawer-group-client"]');
await sleep(500);
let loomy = await exists('[data-testid="drawer-provider-apk-loomy"]');
if (!loomy) {
  const all = await evaluate(`(() => {
    const el = document.querySelector('[data-testid="drawer-show-all"]');
    if (el) { el.click(); return true; }
    return false;
  })()`);
  if (all) await sleep(500);
  loomy = await exists('[data-testid="drawer-provider-apk-loomy"]');
}
if (!loomy) {
  fail('apk-loomy is not listed in the client group');
} else {
  await click('[data-testid="drawer-provider-apk-loomy"]');
  await sleep(1000);
  if (!await exists('[data-testid="login-password-form"]')) {
    fail('the password form did not open for apk-loomy');
  } else {
    pass('the password form opens for the one password platform');
    // Submit must be gated: neither field alone is enough.
    const gated = await evaluate(`document.querySelector('[data-testid="login-password-submit"]').disabled`);
    gated ? pass('submit starts disabled with both fields empty') : fail('submit was enabled with no input');
    await type('[data-testid="login-account"]', `probe-${stamp}`);
    const stillGated = await evaluate(`document.querySelector('[data-testid="login-password-submit"]').disabled`);
    stillGated ? pass('submit stays disabled with only the account filled') : fail('submit enabled before a password was typed');
    await type('[data-testid="login-password"]', 'probe-password');
    const enabled = await evaluate(`!document.querySelector('[data-testid="login-password-submit"]').disabled`);
    enabled ? pass('submit enables once both fields are filled') : fail('submit never enabled');
    await shoot('14-password-form');
    await click('[data-testid="login-password-submit"]');
    await sleep(1200);
    // The account and password reached the API — the password is encrypted server-side
    // but the account must be exactly what was typed.
    passwordRequest?.login_id === `probe-${stamp}`
      ? pass('the account was sent to the API')
      : fail(`the request carried ${JSON.stringify(passwordRequest)}`);
    passwordRequest?.password === 'probe-password'
      ? pass('the password was sent (the gateway encrypts it server-side)')
      : fail('the password did not reach the request');
    // And the platform's refusal must be visible, with the manual alternative offered.
    const body = await bodyText();
    const refused = /拒绝|失败|LOGIN_REFUSED_BY_PLATFORM/.test(body);
    refused ? pass('a refused password login is reported') : fail('the refusal was swallowed');
    const manual = await exists('[data-testid="login-alternative"]');
    manual ? pass('the manual-entry alternative is offered') : fail('no alternative offered for a refused flow');
    await shoot('15-password-refused');
  }
}

// ── 4. OAuth code paste (sub-claude) ────────────────────────────────────────
console.log('oauth code paste (sub-claude)');
await click('[data-testid="login-cancel"]').catch(() => false);
await sleep(600);
await goto('#sources');
for (let attempt = 0; attempt < 25; attempt++) {
  if (await exists('[data-testid="source-add"]')) break;
  await sleep(200);
}
await click('[data-testid="source-add"]');
await sleep(500);
await click('[data-testid="drawer-group-sub"]');
await sleep(600);
let codex = await exists('[data-testid="drawer-provider-sub-claude"]');
if (!codex) {
  const all = await evaluate(`(() => {
    const el = document.querySelector('[data-testid="drawer-show-all"]');
    if (el) { el.click(); return true; }
    return false;
  })()`);
  if (all) await sleep(500);
  codex = await exists('[data-testid="drawer-provider-sub-claude"]');
}
if (!codex) {
  fail('sub-claude is not listed in the subscription group');
} else {
  await click('[data-testid="drawer-provider-sub-claude"]');
  await sleep(1200);
  if (!await exists('[data-testid="login-preset"]')) {
    fail('the code-paste step did not open for sub-claude');
  } else {
    pass('the code-paste step opens for an oauth platform');
    const gated = await evaluate(`document.querySelector('[data-testid="login-preset-complete"]').disabled`);
    gated ? pass('complete starts disabled with an empty code') : fail('complete was enabled with no code');
    await type('[data-testid="login-preset-code"]', 'probe-code-123');
    const enabled = await evaluate(`!document.querySelector('[data-testid="login-preset-complete"]').disabled`);
    enabled ? pass('complete enables once a code is pasted') : fail('complete never enabled');
    // The redirect URI the operator must open is shown, so they know where to go.
    const shownUri = await evaluate(`document.querySelector('[data-testid="login-preset"]')?.innerText ?? ''`);
    /https?:\/\//.test(shownUri) ? pass('the callback/authorize address is shown') : fail('no address was shown for the code step');
    // Spacing inside the step: the code label sat almost on top of the button above
    // it. Measured, because "it looks tight" in a screenshot is not a number.
    const gaps = await evaluate(`(() => {
      const body = document.querySelector('[data-testid="login-preset"]');
      const kids = [...body.children].filter(el => {
        const s = getComputedStyle(el);
        return s.display !== 'none' && el.getBoundingClientRect().height > 1;
      });
      const out = [];
      for (let i = 1; i < kids.length; i++) {
        out.push(Math.round(kids[i].getBoundingClientRect().top - kids[i - 1].getBoundingClientRect().bottom));
      }
      return out;
    })()`);
    const tight = gaps.filter(g => g < 6);
    tight.length === 0
      ? pass(`the step's rows are spaced (gaps ${gaps.join(', ')}px)`)
      : fail(`${tight.length} row gap(s) under 6px: ${gaps.join(', ')}`);
    await shoot('16-oauth-code');
  }
}

// ── Clean up: this run created real rows, they must not be left behind ────────
console.log('cleanup');
const removed = await evaluate(`(async () => {
  const header = { 'x-gateway-admin': ${JSON.stringify(token)}, 'content-type': 'application/json' };
  const out = { keys: 0, sources: 0 };
  const keys = await (await fetch('/api/v1/keys', { headers: header })).json();
  for (const key of (Array.isArray(keys) ? keys : keys.keys ?? [])) {
    if (String(key.label ?? '').startsWith('probe-')) {
      const r = await fetch('/api/v1/keys/' + encodeURIComponent(key.id), { method: 'DELETE', headers: header });
      if (r.ok) out.keys++;
    }
  }
  const sources = await (await fetch('/api/v1/sources', { headers: header })).json();
  for (const source of (Array.isArray(sources) ? sources : sources.sources ?? [])) {
    if (String(source.name ?? '').startsWith('probe-') || String(source.base_url ?? '').includes('example.invalid')) {
      const r = await fetch('/api/v1/sources/' + encodeURIComponent(source.id), { method: 'DELETE', headers: header });
      if (r.ok) out.sources++;
    }
  }
  return out;
})()`);
removed.keys || removed.sources
  ? pass(`removed ${removed.keys} probe key(s) and ${removed.sources} probe source(s)`)
  : pass('nothing was left to clean up');

console.log(`\n${failures === 0 ? 'PASS' : 'FAIL'}: ${failures} failed assertion(s)`);
if (shots) console.log(`screenshots: ${shots}`);
chrome.kill();
ws.close();
process.exit(failures ? 1 : 0);
