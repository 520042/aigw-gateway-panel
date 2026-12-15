#!/usr/bin/env node
// Drives the pasted-callback form the way a person does, and proves the whole loop.
//
//   node scripts/login-paste-e2e.mjs --port 18815 --token <admin token>
//
// Why this exists next to `login-drawer-audit.mjs`: that one measures *layout* —
// geometry, hit-testing, overlap. It never types anything, so it cannot tell whether
// the field accepts text, whether submit reaches the API, or whether the drawer reacts
// correctly to the answer. This script does exactly that, through CDP input events
// rather than by assigning to `.value`, because assigning bypasses React's onChange
// and would make a completely broken field look functional.
//
// The API is intercepted so the run needs no real platform account, but the
// *interface* between console and server is exercised for real: the request body is
// captured and asserted, and both answer shapes (`received`, `already_received`) and
// an error are driven through the actual component.
//
// Exit code 1 on any failed assertion. Screenshots land in the directory given by
// --shots so the result can be looked at, not just trusted.
import { spawn } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { connect } from 'node:net';

const args = new Map();
for (let i = 2; i < process.argv.length; i += 2) args.set(process.argv[i].replace(/^--/, ''), process.argv[i + 1] ?? 'true');
const port = Number(args.get('port') ?? 18815);
const token = args.get('token');
const shots = args.get('shots') ?? null;
if (!token) {
  console.error('Pass --token <admin token>.');
  process.exit(2);
}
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
  /** Send a binary frame — CDP screenshots carry raw image bytes. */
  sendBinary(buffer) {
    const payload = Buffer.from(buffer);
    const mask = randomBytes(4);
    let header;
    if (payload.length < 126) header = Buffer.from([0x82, 0x80 | payload.length]);
    else if (payload.length < 65536) { header = Buffer.alloc(4); header[0] = 0x82; header[1] = 0x80 | 126; header.writeUInt16BE(payload.length, 2); }
    else { header = Buffer.alloc(10); header[0] = 0x82; header[1] = 0x80 | 127; header.writeBigUInt64BE(BigInt(payload.length), 2); }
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
const profile = `${process.env.TEMP ?? '/tmp'}/login-paste-e2e-${process.pid}`;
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

/** Screenshot the whole viewport and write it out. */
async function shoot(name) {
  if (!shots) return;
  const { data } = await send('Page.captureScreenshot', { format: 'png' });
  writeFileSync(`${shots}/${name}.png`, Buffer.from(data, 'base64'));
}

// ── Interception: answer the login API from here, record what the console sent ──
const START = {
  login_id: 'paste-e2e',
  platform: 'apk-trae',
  authorize_url: 'https://www.trae.cn/authorization?auth_from=solo&state=e2e',
  instruction: 'Open authorize_url in a browser, finish signing in, then poll this login.',
  expires_in: 600,
  detail: { loopback: true, redirect_uri: 'http://127.0.0.1:51234/authorize' },
};
/** Mutated per case so one script can drive success, duplicate and failure. */
const scenario = { submit: 'received', failStatus: 0 };
const seen = [];
onEvent = message => {
  if (message.method !== 'Fetch.requestPaused') return;
  const { requestId, request } = message.params;
  const isStart = request.method === 'POST' && !request.url.endsWith('/callback');
  const isCallback = request.method === 'POST' && request.url.endsWith('/callback');
  if (isCallback) seen.push({ callbackUrl: JSON.parse(request.postData ?? '{}').callback_url ?? null, headers: request.headers });
  let status = 200;
  let body;
  if (isStart) body = START;
  else if (isCallback) {
    if (scenario.failStatus) { status = scenario.failStatus; body = { error: { code: 'LOGIN_CALLBACK_URL_INVALID' } }; }
    else body = { status: scenario.submit, poll_after_ms: 0 };
  } else body = { status: 'pending', authorize_url: START.authorize_url, poll_after_ms: 60000 };
  void send('Fetch.fulfillRequest', {
    requestId,
    responseCode: status,
    responseHeaders: [{ name: 'content-type', value: 'application/json' }],
    body: Buffer.from(JSON.stringify(body)).toString('base64'),
  }).catch(() => {});
};

let failures = 0;
const fail = message => { console.log(`  FAIL ${message}`); failures++; };
const pass = message => console.log(`  ok   ${message}`);

await send('Page.enable');
await send('Runtime.enable');
await send('Fetch.enable', { patterns: [{ urlPattern: '*/api/v1/subscriptions/login*' }, { urlPattern: '*/api/v1/subscriptions/login/*' }] });

await send('Emulation.setDeviceMetricsOverride', { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/` });
await sleep(1200);
await evaluate(`sessionStorage.setItem('gateway.console.admin', ${JSON.stringify(token)}); localStorage.setItem('gateway.console.theme','dark');`);
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/?e2e=1#sources` });
let ready = false;
for (let attempt = 0; attempt < 30; attempt++) {
  ready = await evaluate(`Boolean(document.querySelector('[data-testid="source-add"]'))`).catch(() => false);
  if (ready) break;
  await sleep(300);
}
if (!ready) { console.log('FAIL: sources page never rendered'); process.exit(1); }

/** Open the Trae login drawer through the controls an operator uses. */
async function openDrawer() {
  await evaluate(`(async () => {
    const s = ms => new Promise(r => setTimeout(r, ms));
    const add = document.querySelector('[data-testid="source-add"]');
    if (add) { add.click(); await s(400); }
    const group = document.querySelector('[data-testid="drawer-group-client"]');
    if (group) { group.click(); await s(400); }
    let item = document.querySelector('[data-testid="drawer-provider-apk-trae"]');
    if (!item) {
      const all = document.querySelector('[data-testid="drawer-show-all"]');
      if (all) { all.click(); await s(400); }
      item = document.querySelector('[data-testid="drawer-provider-apk-trae"]');
    }
    if (item) item.click();
    await s(900);
    return Boolean(document.querySelector('[data-testid="login-paste-form"]'));
  })()`);
  for (let attempt = 0; attempt < 25; attempt++) {
    if (await evaluate(`Boolean(document.querySelector('[data-testid="login-callback-url"]'))`)) return true;
    await sleep(200);
  }
  return false;
}

/** Click the centre of an element with real mouse events. */
async function clickElement(testId) {
  const box = await evaluate(`(() => {
    const el = document.querySelector('[data-testid="${testId}"]');
    if (!el) return null;
    const r = el.getBoundingClientRect();
    return { x: Math.round(r.left + r.width / 2), y: Math.round(r.top + r.height / 2) };
  })()`);
  if (!box) return false;
  await send('Input.dispatchMouseEvent', { type: 'mousePressed', x: box.x, y: box.y, button: 'left', clickCount: 1 });
  await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: box.x, y: box.y, button: 'left', clickCount: 1 });
  return true;
}

/** Focus the field with a real click, then type with real key events. */
async function typeInto(testId, text) {
  if (!await clickElement(testId)) return false;
  await sleep(120);
  // `insertText` goes through the same input pipeline as typing, so React's onChange
  // fires. Assigning to `.value` would not, and a field wired to nothing would then
  // look like it worked.
  await send('Input.insertText', { text });
  await sleep(150);
  return true;
}

const value = testId => evaluate(`(document.querySelector('[data-testid="${testId}"]')?.value ?? null)`);
const textOf = testId => evaluate(`(document.querySelector('[data-testid="${testId}"]')?.textContent ?? null)`);
const exists = testId => evaluate(`Boolean(document.querySelector('[data-testid="${testId}"]'))`);

// ── Case 1: the field takes text and submit reaches the API ────────────────────
console.log('case 1: typing and submitting');
if (!await openDrawer()) { console.log('FAIL: the paste form never appeared'); process.exit(1); }
await shoot('01-drawer-open');

const typed = 'http://127.0.0.1:51234/authorize?refreshToken=RT_E2E&userJwt=JWT_E2E&state=e2e';
if (!await typeInto('login-callback-url', typed)) fail('could not focus the paste field');
else {
  const got = await value('login-callback-url');
  got === typed ? pass('the field holds what was typed') : fail(`field holds ${JSON.stringify(got)}`);
}
// The submit button starts disabled and must enable on input alone — that is the one
// signal that React saw the change rather than the browser holding it invisibly.
const enabled = await evaluate(`!document.querySelector('[data-testid="login-paste-submit"]').disabled`);
enabled ? pass('submit is enabled once text is present') : fail('submit stayed disabled after typing');
// The window must not contradict itself: the generic "nothing to enter here" line
// sat directly above the paste field asking for exactly that. Caught only by looking
// at a screenshot — every geometric probe passed.
const copy = await evaluate(`document.querySelector('[data-testid="login-step"]')?.innerText ?? ''`);
const contradictory = /不需要输入代码/.test(copy) && /粘贴/.test(copy);
!contradictory
  ? pass('the step does not contradict itself about entering a code')
  : fail('the step says "no code to enter" above a field that asks for one');
await shoot('02-typed');

await clickElement('login-paste-submit');
await sleep(700);
const sent = seen.at(-1);
if (!sent) fail('no callback request reached the API');
else {
  sent.callbackUrl === typed ? pass('the whole URL was sent, unchanged') : fail(`sent ${JSON.stringify(sent.callbackUrl)}`);
  // The admin header must ride along: it is a console call, not a browser redirect.
  const header = Object.entries(sent.headers ?? {}).find(([k]) => k.toLowerCase() === 'x-gateway-admin');
  header ? pass('the admin header was sent') : fail('the admin header was missing');
}
const note = await textOf('login-paste-note').catch(() => null);
note && note.includes('正在换取凭据') ? pass('the note says the exchange is in progress') : fail(`note was ${JSON.stringify(note)}`);
// The field clears so a second paste is not accidental.
const cleared = await value('login-callback-url');
cleared === '' ? pass('the field cleared after submitting') : fail(`field still holds ${JSON.stringify(cleared)}`);
await shoot('03-submitted');

// ── Case 2: a duplicate paste is reported, not disguised as success ────────────
console.log('case 2: duplicate paste');
scenario.submit = 'already_received';
await typeInto('login-callback-url', 'http://127.0.0.1:51234/authorize?code=LATE&state=e2e');
await clickElement('login-paste-submit');
await sleep(700);
const dup = await textOf('login-paste-note').catch(() => null);
dup && dup.includes('不会覆盖') ? pass('a duplicate paste is reported as ignored') : fail(`note was ${JSON.stringify(dup)}`);
await shoot('04-duplicate');

// ── Case 3: a refused paste surfaces the server's reason ───────────────────────
console.log('case 3: refused paste');
scenario.submit = 'received';
scenario.failStatus = 400;
await typeInto('login-callback-url', 'http://127.0.0.1:51234/authorize');
await clickElement('login-paste-submit');
await sleep(900);
const shown = await evaluate(`(() => {
  const form = document.querySelector('[data-testid="login-paste-error"]');
  return {
    inline: form ? form.textContent : null,
    status: document.querySelector('[data-testid="login-status"]')?.textContent ?? null,
    bodyHasCode: document.body.innerText.includes('LOGIN_CALLBACK_URL_INVALID'),
  };
})()`);
shown.inline
  ? pass(`the refusal is shown next to the field: ${JSON.stringify(shown.inline.slice(0, 80))}`)
  : fail(`the refusal was swallowed (inline=${JSON.stringify(shown.inline)}, status=${JSON.stringify(shown.status)}, bodyHasCode=${shown.bodyHasCode})`);
// And it must read as a sentence, not as a bare code: the operator cannot act on
// `LOGIN_CALLBACK_URL_INVALID`.
if (shown.inline && /LOGIN_CALLBACK_URL_INVALID/.test(shown.inline) && !/复制|地址|回调/.test(shown.inline)) {
  fail('the refusal is only a code, with no explanation');
} else if (shown.inline) {
  pass('the refusal is explained in words, not just a code');
}
// A literal `**` in a rendered message is markdown that never became formatting:
// the operator reads asterisks around a word. Found in a screenshot, not by a probe.
if (shown.inline && shown.inline.includes('**')) fail('the message leaks markdown emphasis into the UI');
else if (shown.inline) pass('the message has no raw markdown left in it');
// And the failure must not claim the login finished.
const authorized = await evaluate(`document.body.innerText.includes('已授权')`);
!authorized ? pass('a refused paste does not claim success') : fail('the drawer reports success after a refusal');
await shoot('05-refused');

// ── Every viewport gets a look, not just the desktop one ──────────────────────
// A phone is exactly where a loopback login is most likely to be needed and least
// likely to be tested: a two-column field/button row is the shape that breaks first.
console.log('case 4: viewports');
for (const [name, width, height, mobile] of [['phone', 390, 844, true], ['tablet', 800, 1000, true], ['desktop', 1440, 900, false]]) {
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile, screenOrientation: { angle: 0, type: 'portraitPrimary' } });
  await sleep(400);
  const geometry = await evaluate(`(() => {
    const input = document.querySelector('[data-testid="login-callback-url"]');
    const button = document.querySelector('[data-testid="login-paste-submit"]');
    if (!input || !button) return null;
    const i = input.getBoundingClientRect();
    const b = button.getBoundingClientRect();
    return {
      input: Math.round(i.width),
      button: Math.round(b.width),
      overflow: b.right > document.documentElement.clientWidth + 1 || i.left < -1,
      overlap: Math.min(i.right, b.right) - Math.max(i.left, b.left) > 2
        && Math.min(i.bottom, b.bottom) - Math.max(i.top, b.top) > 2,
    };
  })()`);
  if (!geometry) { fail(`${name}: the paste form is not in the DOM`); continue; }
  const problems = [];
  if (geometry.overflow) problems.push('overflows the viewport');
  if (geometry.overlap) problems.push('input overlaps the button');
  if (geometry.input < 120) problems.push(`input only ${geometry.input}px wide`);
  problems.length
    ? fail(`${name} ${width}x${height}: ${problems.join('; ')}`)
    : pass(`${name} ${width}x${height}: input ${geometry.input}px, button ${geometry.button}px, no overlap`);
  await shoot(`06-${name}`);
}

console.log(`\n${failures === 0 ? 'PASS' : 'FAIL'}: ${failures} failed assertion(s)`);
if (shots) console.log(`screenshots: ${shots}`);
chrome.kill();
ws.close();
process.exit(failures ? 1 : 0);
