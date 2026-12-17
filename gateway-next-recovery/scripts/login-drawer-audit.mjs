#!/usr/bin/env node
// Measures the loopback hint inside a real login drawer, at three viewports.
//
//   node scripts/login-drawer-audit.mjs --port 18815 --token <admin token>
//
// Why a separate script instead of another `ui-probes` entry: the hint only exists
// inside a *started* login, so the drawer has to be opened, a start request answered,
// and the DOM measured while it sits in the waiting state. `ui-audit.mjs` walks page
// snapshots and never opens that drawer.
//
// The platform request is intercepted, not sent: this measures layout, and a real
// Trae start would bind a listener and register a pending flow on the server for
// nothing. What is served back is the exact shape the backend produces for a
// loopback platform — `detail.loopback` plus `detail.redirect_uri`.
//
// Exit code 1 when a probe finds anything.
import { spawn } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import { existsSync } from 'node:fs';
import { connect } from 'node:net';

const args = new Map();
for (let i = 2; i < process.argv.length; i += 2) args.set(process.argv[i].replace(/^--/, ''), process.argv[i + 1] ?? 'true');
const port = Number(args.get('port') ?? 18815);
const token = args.get('token');
if (!token) {
  console.error('Pass --token <admin token>.');
  process.exit(2);
}

/** Minimal RFC 6455 client, same reasoning as ui-audit.mjs: no npm dependency. */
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
const profile = `${process.env.TEMP ?? '/tmp'}/login-drawer-audit-${process.pid}`;
const chrome = spawn(findChrome(), [
  '--headless=new', `--remote-debugging-port=${debugPort}`, '--no-first-run', '--no-default-browser-check',
  '--disable-gpu', `--user-data-dir=${profile}`, 'about:blank',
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
// One reader, and it dispatches both replies and events. Two loops calling `next()`
// would take frames from each other: the command that was waiting for its reply would
// get the other loop's event instead, and the script would hang with no output.
const startHandler = () => {};
let onEvent = startHandler;
ws.frames.length = 0;
(async () => {
  for (;;) {
    const raw = await ws.next().catch(() => null);
    if (raw === null) return;
    const message = JSON.parse(raw);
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

// The start response for a loopback platform, byte-for-byte the shape the backend
// produces (see `begin_from_catalogue`).
const START = {
  login_id: 'audit-loopback',
  platform: 'apk-trae',
  authorize_url: 'https://www.trae.cn/authorization?auth_from=solo&state=audit',
  instruction: 'Open authorize_url in a browser, finish signing in, then poll this login.',
  expires_in: 600,
  detail: { loopback: true, redirect_uri: 'http://127.0.0.1:51234/authorize' },
};

await send('Page.enable');
await send('Runtime.enable');
await send('Fetch.enable', { patterns: [{ urlPattern: '*/api/v1/subscriptions/login*' }] });
const intercepted = [];
// Answer the start and poll requests from the audit instead of the gateway. A real
// start would bind a port and register a pending flow for a login nobody finishes.
onEvent = message => {
  if (message.method !== 'Fetch.requestPaused') return;
  const { requestId, request } = message.params;
  const isStart = request.method === 'POST';
  const body = Buffer.from(JSON.stringify(isStart
    ? START
    : { status: 'pending', authorize_url: START.authorize_url, poll_after_ms: 60000 })).toString('base64');
  intercepted.push(`${request.method} ${new URL(request.url).pathname}`);
  void send('Fetch.fulfillRequest', {
    requestId,
    responseCode: 200,
    responseHeaders: [{ name: 'content-type', value: 'application/json' }],
    body,
  }).catch(() => {});
};

const VIEWPORTS = [
  { name: 'phone', width: 390, height: 844 },
  { name: 'tablet', width: 800, height: 1000 },
  { name: 'desktop', width: 1440, height: 900 },
];

// Three laws from UI-VERIFY.md, applied to the hint:
//   present ≠ visible      → measure rect + computed style, not existence
//   no overlap reported ≠ no overlap → hit-test the hint's own centre
//   a wrong measurement window manufactures defects → wait for the waiting state
const PROBE = `(() => {
  const hint = document.querySelector('[data-testid="login-loopback"]');
  const drawer = document.querySelector('[data-testid="login-drawer"]');
  const status = document.querySelector('[data-testid="login-status"]');
  const link = document.querySelector('[data-testid="login-authorize"]');
  const report = { found: Boolean(hint), drawer: Boolean(drawer), status: Boolean(status) };
  if (!hint) return report;
  const cs = getComputedStyle(hint);
  const r = hint.getBoundingClientRect();
  report.display = cs.display;
  report.visibility = cs.visibility;
  report.opacity = cs.opacity;
  report.rect = { top: Math.round(r.top), bottom: Math.round(r.bottom), left: Math.round(r.left), right: Math.round(r.right), w: Math.round(r.width), h: Math.round(r.height) };
  report.text = (hint.textContent || '').trim().slice(0, 200);
  report.uri = (hint.querySelector('code')?.textContent || '').trim();
  report.viewport = { w: document.documentElement.clientWidth, h: window.innerHeight };
  report.overflowsViewport = r.right > document.documentElement.clientWidth + 1 || r.left < -1;
  // Painted? Hit-test the centre of the visible part; the element itself or a child
  // may own the point, but anything else means something covers it.
  const cx = Math.round((Math.max(r.left, 0) + Math.min(r.right, report.viewport.w)) / 2);
  const cy = Math.round((Math.max(r.top, 0) + Math.min(r.bottom, report.viewport.h)) / 2);
  const top = document.elementFromPoint(cx, cy);
  report.covered = !(top && (hint.contains(top) || top === hint));
  report.coverTag = top ? top.tagName.toLowerCase() + '.' + (top.className || '').toString().slice(0, 24) : null;
  // Does the hint collide with the status line or the authorize button?
  const collides = el => {
    if (!el) return false;
    const b = el.getBoundingClientRect();
    return Math.min(r.right, b.right) - Math.max(r.left, b.left) > 2 && Math.min(r.bottom, b.bottom) - Math.max(r.top, b.top) > 2;
  };
  report.collidesStatus = collides(status);
  report.collidesLink = collides(link);
  report.scrollWidth = hint.scrollWidth;
  report.clientWidth = hint.clientWidth;
  report.textClipped = hint.scrollWidth > hint.clientWidth + 1;

  // The paste field: the way a login finishes when the browser is not on the
  // gateway's machine. It must be visible and usable at every width, not just the
  // desktop one — a phone is exactly where the loopback redirect cannot arrive.
  const form = document.querySelector('[data-testid="login-paste-form"]');
  const input = document.querySelector('[data-testid="login-callback-url"]');
  const submit = document.querySelector('[data-testid="login-paste-submit"]');
  report.paste = { form: Boolean(form), input: Boolean(input), submit: Boolean(submit) };
  if (form && input && submit) {
    const fr = form.getBoundingClientRect();
    const ir = input.getBoundingClientRect();
    const sr = submit.getBoundingClientRect();
    const vw = document.documentElement.clientWidth;
    report.paste.formRect = { top: Math.round(fr.top), bottom: Math.round(fr.bottom), w: Math.round(fr.width), h: Math.round(fr.height) };
    report.paste.inputWidth = Math.round(ir.width);
    report.paste.submitWidth = Math.round(sr.width);
    report.paste.overflows = fr.right > vw + 1 || fr.left < -1;
    // The input must keep a usable width after the button takes its share. A field
    // squeezed to a few pixels still "exists" while being impossible to read back.
    report.paste.inputTooNarrow = ir.width < 120;
    // Displayed side by side, the two must not collide.
    report.paste.overlapsButton = Math.min(ir.right, sr.right) - Math.max(ir.left, sr.left) > 2
      && Math.min(ir.bottom, sr.bottom) - Math.max(ir.top, sr.top) > 2;
    // And the input's centre must be the input, not something painted over it.
    const icx = Math.round((ir.left + ir.right) / 2);
    const icy = Math.round((ir.top + ir.bottom) / 2);
    const itop = document.elementFromPoint(icx, icy);
    report.paste.inputCovered = !(itop && (input === itop || input.contains(itop)));
  }
  return report;
})()`;

let failures = 0;
for (const viewport of VIEWPORTS) {
  await send('Emulation.setDeviceMetricsOverride', {
    width: viewport.width, height: viewport.height, deviceScaleFactor: 1,
    mobile: viewport.width < 760, screenOrientation: { angle: 0, type: 'portraitPrimary' },
  });
  // The token has to be in sessionStorage *before* the first navigation. A bare
  // `#sources` URL is a same-document hash change: it does not reload, so on the first
  // pass the login screen was still mounted and every control was missing. Loading
  // `/app/` with no hash, then the hash, guarantees a document that has already read
  // the token.
  await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/` });
  await sleep(1200);
  await evaluate(`sessionStorage.setItem('gateway.console.admin', ${JSON.stringify(token)}); localStorage.setItem('gateway.console.theme','dark');`);
  await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/?v=${viewport.name}#sources` });
  // Wait for the shell rather than guessing a duration: a narrow viewport paints the
  // same app, just slower, and a fixed sleep would report "did not load" for a page
  // that was still mounting.
  let ready = false;
  for (let attempt = 0; attempt < 30; attempt++) {
    ready = await evaluate(`Boolean(document.querySelector('[data-testid="source-add"]'))`).catch(() => false);
    if (ready) break;
    await sleep(300);
  }
  if (!ready) {
    const hint = await evaluate('document.body.innerText.slice(0, 160)').catch(() => '');
    console.log(`FAIL ${viewport.name}: sources page never rendered 添加源 (saw: ${JSON.stringify(hint)})`);
    failures++;
    continue;
  }

  // The operator's own path: 添加源 → 客户端反代 → Trae。Not a synthetic click on an
  // internal handler: every step here is a control the console actually renders, so a
  // broken drawer fails this audit instead of being clickable only from a test.
  const opened = await evaluate(`(async () => {
    const sleep = ms => new Promise(r => setTimeout(r, ms));
    if (!document.querySelector('.app-shell')) return { error: 'sources page did not load behind the token' };
    const add = document.querySelector('[data-testid="source-add"]');
    if (!add) return { error: 'no 添加源 button on the sources page' };
    add.click();
    await sleep(400);
    const group = document.querySelector('[data-testid="drawer-group-client"]');
    if (!group) return { error: 'the add-source drawer did not offer the client category' };
    group.click();
    await sleep(400);
    // The entry may sit beyond the visible slice; the picker's own "show all" reveals it.
    let item = document.querySelector('[data-testid="drawer-provider-apk-trae"]');
    if (!item) {
      const all = document.querySelector('[data-testid="drawer-show-all"]');
      if (all) { all.click(); await sleep(400); }
      item = document.querySelector('[data-testid="drawer-provider-apk-trae"]');
    }
    if (!item) return { error: 'apk-trae is not listed in the client category' };
    item.click();
    await sleep(900);
    return { clicked: true };
  })()`);
  if (opened.error) {
    console.log(`FAIL ${viewport.name}: ${opened.error}`);
    failures++;
    continue;
  }
  await sleep(1200);
  // `--inject <style>` proves the probe can fail. A green audit that has never been
  // shown to detect the defect it looks for is a measurement of nothing: this is the
  // rule from UI-VERIFY.md, and the loopback hint is exactly the kind of element that
  // can pass while being covered or clipped.
  if (args.has('inject')) {
    const css = args.get('inject');
    await evaluate(`(() => { const s = document.createElement('style'); s.textContent = ${JSON.stringify(css)}; document.head.appendChild(s); return true; })()`);
    await sleep(200);
  }
  if (args.has('occlude')) {
    // A real element over the hint, not a pseudo-element: `::after` is not part of
    // the hit-test chain in the way a painted box is, so a pseudo-element would let
    // the coverage probe stay green while the operator sees nothing.
    await evaluate(`(() => {
      const hint = document.querySelector('[data-testid="login-loopback"]');
      if (!hint) return false;
      const r = hint.getBoundingClientRect();
      const cover = document.createElement('div');
      cover.id = 'audit-occluder';
      cover.style.cssText = 'position:fixed;z-index:99999;background:#000;' +
        'left:' + r.left + 'px;top:' + r.top + 'px;width:' + r.width + 'px;height:' + r.height + 'px';
      document.body.appendChild(cover);
      return true;
    })()`);
    await sleep(200);
  }
  const report = await evaluate(PROBE);
  const problems = [];
  if (!report.found) problems.push('the hint was not rendered for a loopback platform');
  if (report.found) {
    if (report.display === 'none' || report.visibility === 'hidden' || Number(report.opacity) === 0) problems.push('the hint is present but not visible');
    if (report.rect.h < 12) problems.push(`the hint is ${report.rect.h}px tall — collapsed`);
    if (report.overflowsViewport) problems.push('the hint extends past the viewport');
    if (report.covered) problems.push(`the hint is covered by ${report.coverTag}`);
    if (report.collidesStatus) problems.push('the hint overlaps the status line');
    if (report.collidesLink) problems.push('the hint overlaps the authorize button');
    if (report.textClipped) problems.push(`the hint's text is clipped (${report.scrollWidth} > ${report.clientWidth})`);
    if (!report.uri.includes('127.0.0.1')) problems.push('the declared callback is not shown');
    if (!report.paste?.form) problems.push('a loopback login offers no way to paste the callback back');
    if (report.paste?.form) {
      if (report.paste.overflows) problems.push('the paste form extends past the viewport');
      if (report.paste.inputTooNarrow) problems.push(`the paste input is only ${report.paste.inputWidth}px wide`);
      if (report.paste.overlapsButton) problems.push('the paste input overlaps the submit button');
      if (report.paste.inputCovered) problems.push('the paste input is covered');
    }
  }
  if (!report.status) problems.push('the status line is missing');
  const verdict = problems.length ? 'FAIL' : 'PASS';
  if (problems.length) failures++;
  console.log(`${verdict} ${viewport.name} ${viewport.width}x${viewport.height}: ${problems.length ? problems.join('; ') : `hint ${report.rect.w}x${report.rect.h} at ${report.rect.top}px, callback shown, paste input ${report.paste?.inputWidth}px, no overlap`}`);
  if (problems.length) console.log('   ' + JSON.stringify(report));
}

console.log(`intercepted: ${[...new Set(intercepted)].join(', ') || '(none — the drawer never called the API)'}`);
chrome.kill();
ws.close();
process.exit(failures ? 1 : 0);
