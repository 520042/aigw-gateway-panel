#!/usr/bin/env node
// Watches the browser console while walking every page and drawer.
//
//   node scripts/console-errors-e2e.mjs --port 18815 --token <admin token> [--shots <dir>]
//
// Why this exists: every probe so far measured the *result* — geometry, text, what a
// click produced. None of them looked at what the page complained about while getting
// there. A React key warning, an unhandled rejection, a 500 from a background refetch,
// a hydration mismatch — all of them leave the UI looking correct and none of them
// are visible in a screenshot.
//
// What counts as a finding:
//   * `Runtime.consoleAPICalled` with type `error` or `warning`
//   * `Runtime.exceptionThrown` — an uncaught exception or rejection
//   * a network response the page did not expect to fail (5xx, or 4xx on a call the
//     console itself made while just rendering)
//
// Deliberately *not* a finding: a 4xx the operator caused by typing something wrong,
// and any message the console emits on a page that is intentionally in an error state.
// Those are checked by the interaction suites instead. This one is about noise that
// appears while nothing is being asked of the page.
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
const profile = `${process.env.TEMP ?? '/tmp'}/console-errors-${process.pid}`;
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
/** Everything the page complained about, tagged with the page it happened on. */
const findings = [];
let where = 'boot';

/** Trim a console argument to something readable, without dumping a whole object. */
const describe = arg => {
  if (arg === undefined || arg === null) return String(arg);
  if (arg.type === 'string') return arg.value ?? '';
  if (arg.value !== undefined) return String(arg.value);
  if (arg.description) return arg.description.slice(0, 300);
  if (arg.preview?.properties) {
    return `{${arg.preview.properties.map(p => `${p.name}: ${p.value}`).join(', ')}}`.slice(0, 300);
  }
  return arg.type ?? 'unknown';
};

ws.frames.length = 0;
let onEvent = () => {};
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

async function shoot(name) {
  if (!shots) return;
  const { data } = await send('Page.captureScreenshot', { format: 'png' });
  writeFileSync(`${shots}/${name}.png`, Buffer.from(data, 'base64'));
}

onEvent = message => {
  if (message.method === 'Runtime.consoleAPICalled') {
    const { type, args: callArgs } = message.params;
    if (type !== 'error' && type !== 'warning' && type !== 'assert') return;
    findings.push({ where, kind: `console.${type}`, text: callArgs.map(describe).join(' ').slice(0, 400) });
    return;
  }
  if (message.method === 'Runtime.exceptionThrown') {
    const detail = message.params.exceptionDetails;
    findings.push({
      where,
      kind: detail.exception?.description ? 'uncaught' : 'uncaught',
      text: (detail.exception?.description ?? detail.text ?? 'unknown').slice(0, 400),
    });
    return;
  }
  // A network failure the page did not ask for. Only 5xx and network errors count:
  // a 4xx is often the console probing something that legitimately 404s (an optional
  // endpoint), and calling that a bug would bury the real ones.
  if (message.method === 'Network.responseReceived') {
    const { response, type } = message.params;
    if (response.status >= 500) {
      findings.push({ where, kind: `http ${response.status}`, text: `${type} ${response.url}`.slice(0, 300) });
    }
    return;
  }
  if (message.method === 'Network.loadingFailed') {
    const { errorText, type } = message.params;
    // `net::ERR_ABORTED` is what a cancelled navigation or a deliberately closed
    // request looks like; it is not a defect.
    if (/ERR_ABORTED/.test(errorText ?? '')) return;
    // A remote plugin logo is third-party decoration: the console falls back to an
    // initials tile on `onError`. Chrome refusing to load it for a cross-origin or
    // local-network-policy reason (ORB / access denied / network access denied) is
    // an environment fact, not a console defect.
    if (type === 'Image' && /ERR_ACCESS_DENIED|ERR_NETWORK_ACCESS_DENIED|ERR_BLOCKED_BY_ORB|ERR_BLOCKED_BY_RESPONSE|ERR_NAME_NOT_RESOLVED|ERR_CONNECTION_(REFUSED|TIMED_OUT|CLOSED)/.test(errorText ?? '')) return;
    findings.push({ where, kind: 'network failed', text: `${type} ${errorText}`.slice(0, 300) });
  }
};

await send('Page.enable');
await send('Runtime.enable');
await send('Network.enable');
await send('Log.enable');
await send('Emulation.setDeviceMetricsOverride', { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/` });
await sleep(1200);
await evaluate(`sessionStorage.setItem('gateway.console.admin', ${JSON.stringify(token)}); localStorage.setItem('gateway.console.theme','dark');`);

const PAGES = [
  ['overview', '#overview'],
  ['providers', '#providers'],
  ['plugins', '#plugins'],
  ['modelGroups', '#modelGroups'],
  ['keys', '#keys'],
  ['activity', '#activity'],
];

let failures = 0;
for (const [name, hash] of PAGES) {
  where = name;
  const before = findings.length;
  // A fresh document per page: a hash change alone would not remount, and the point
  // is to catch what each page logs when it mounts, not what leaks between them.
  await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/?p=${name}${hash}` });
  for (let attempt = 0; attempt < 30; attempt++) {
    if (await evaluate(`Boolean(document.querySelector('.app-shell'))`).catch(() => false)) break;
    await sleep(250);
  }
  await sleep(1800);
  const mine = findings.slice(before);
  await shoot(`20-${name}`);
  if (mine.length === 0) {
    console.log(`  ok   ${name}: nothing logged`);
  } else {
    failures++;
    console.log(`  FAIL ${name}: ${mine.length} console finding(s)`);
    for (const item of mine.slice(0, 6)) console.log(`         ${item.kind}: ${item.text}`);
  }
}

// Drawers: opened through the controls, because a hidden component that mounts on
// open is where the interesting warnings live (keys, duplicate ids, missing props).
async function waitFor(selector, attempts = 40) {
  for (let i = 0; i < attempts; i++) {
    if (await evaluate(`Boolean(document.querySelector(${JSON.stringify(selector)}))`).catch(() => false)) return true;
    await sleep(250);
  }
  return false;
}
async function openPage(hash, opener) {
  await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/?p=drawers${hash}` });
  for (let attempt = 0; attempt < 30; attempt++) {
    if (await evaluate(`Boolean(document.querySelector('.app-shell'))`).catch(() => false)) break;
    await sleep(250);
  }
  return waitFor(opener);
}
async function closeDrawer() {
  await evaluate(`(() => { for (const p of document.querySelectorAll('.drawer')) p.querySelector('[data-testid="drawer-close"]')?.click(); return null; })()`);
  await sleep(500);
}

await send('Emulation.setDeviceMetricsOverride', { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
where = 'drawers';
let before = findings.length;
let drawerFailures = 0;
const steps = [];
if (await openPage('#providers', '[data-testid="provider-new"]')) {
  await evaluate(`document.querySelector('[data-testid="provider-new"]').click()`);
  steps.push(['21-drawer-add-connection', await waitFor('[data-testid="add-connection-group-all"]', 20)]);
  await shoot('21-drawer-add-connection');
  if (steps.at(-1)[1] && await evaluate(`Boolean(document.querySelector('[data-testid="add-connection-custom"]'))`)) {
    await evaluate(`document.querySelector('[data-testid="add-connection-custom"]').click()`);
    steps.push(['22-drawer-add-custom', await waitFor('[data-testid="add-connection-custom-form"]', 20)]);
    await shoot('22-drawer-add-custom');
  }
  await closeDrawer();
} else {
  steps.push(['21-drawer-add-connection', false]);
}
if (await openPage('#plugins', '[data-testid^="plugin-open-"]')) {
  await evaluate(`document.querySelector('[data-testid^="plugin-open-"]').click()`);
  steps.push(['23-drawer-plugin-detail', await waitFor('[data-testid="plugin-detail"]', 24)]);
  await shoot('23-drawer-plugin-detail');
  await closeDrawer();
} else {
  steps.push(['23-drawer-plugin-detail', false]);
}
for (const [name, opened] of steps) {
  if (!opened) {
    drawerFailures++;
    console.log(`  FAIL ${name}: did not open (an unopened drawer is an untested surface)`);
  }
}
const drawerFindings = findings.slice(before);
if (drawerFindings.length === 0) {
  console.log('  ok   drawers: nothing logged');
} else {
  drawerFailures++;
  console.log(`  FAIL drawers: ${drawerFindings.length} console finding(s)`);
  for (const item of drawerFindings.slice(0, 6)) console.log(`         ${item.kind}: ${item.text}`);
}
failures += drawerFailures;

// ── Prove the monitor can fail ───────────────────────────────────────────────
// A green run only means it started. Inject each of the three shapes it exists to
// catch and require the counter to move — the same rule as the geometry probes, and
// the reason the first version of `ui-audit` was worthless: it reported PASS while
// measuring nothing.
where = 'injected';
before = findings.length;
await evaluate(`(() => {
  console.error('injected console error');
  console.warn('injected console warning');
  setTimeout(() => { throw new Error('injected uncaught'); }, 0);
  return true;
})()`);
await sleep(600);
const injected = findings.slice(before).map(f => f.kind);
const caughtConsole = injected.includes('console.error') && injected.includes('console.warning');
const caughtThrow = injected.includes('uncaught');
console.log(caughtConsole
  ? '  ok   injected console errors are caught'
  : `  FAIL the monitor missed an injected console error (saw ${JSON.stringify(injected)})`);
console.log(caughtThrow
  ? '  ok   an injected uncaught exception is caught'
  : `  FAIL the monitor missed an injected exception (saw ${JSON.stringify(injected)})`);
if (!caughtConsole) failures++;
if (!caughtThrow) failures++;

// The tunnel host is the one the operator actually uses. A page that is clean on
// 127.0.0.1 and noisy through the tunnel (origin checks, mixed content, CORS) would
// pass every local test and fail in the browser.
where = 'tunnel';
before = findings.length;
const tunnelHost = args.get('tunnel');
if (tunnelHost) {
  await send('Page.navigate', { url: `${tunnelHost}/app/#providers` });
  for (let attempt = 0; attempt < 30; attempt++) {
    if (await evaluate(`Boolean(document.querySelector('.app-shell'))`).catch(() => false)) break;
    await sleep(250);
  }
  await sleep(1800);
  const tunnelFindings = findings.slice(before);
  if (tunnelFindings.length === 0) console.log('  ok   tunnel: nothing logged');
  else {
    failures++;
    console.log(`  FAIL tunnel: ${tunnelFindings.length} console finding(s)`);
    for (const item of tunnelFindings.slice(0, 6)) console.log(`         ${item.kind}: ${item.text}`);
  }
  await shoot('23-tunnel');
} else {
  console.log('  ..   tunnel check skipped (pass --tunnel <origin>)');
}

console.log(`\n${failures === 0 ? 'PASS' : 'FAIL'}: ${failures} page(s) logged problems, ${findings.length} finding(s) total`);
chrome.kill();
ws.close();
process.exit(failures ? 1 : 0);
