#!/usr/bin/env node
// Proves that leaving a page stops its polling, and that coming back resumes it.
//
//   node scripts/ui-page-idle-audit.mjs --port 18816 --token <admin token>
//
// This is the numeric half of the M2 change: visited pages stay mounted (drafts
// survive), but a page that is not the active route — or a tab that is not
// visible — must not keep talking to the gateway. Counts every /api/v1 request
// the browser makes in a 10 s window while Activity is on screen, then again
// after navigating away. Zero dependencies, same raw-WebSocket CDP client as
// ui-audit.mjs.
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { existsSync } from 'node:fs';
import { connect } from 'node:net';

const args = new Map();
for (let i = 2; i < process.argv.length; i += 2) {
  args.set(process.argv[i].replace(/^--/, ''), process.argv[i + 1] ?? 'true');
}
const port = Number(args.get('port') ?? 18815);
const token = args.get('token');
const windowMs = Number(args.get('window') ?? 10_000);
if (!token) {
  console.error('Pass --token <admin token>.');
  process.exit(2);
}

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
      this.socket.once('connect', () => {
        this.socket.write(
          `GET ${pathname} HTTP/1.1\r\nHost: ${hostname}:${p}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n` +
          `Sec-WebSocket-Key: ${this.key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
        );
      });
      let handshake = '';
      const onData = chunk => {
        handshake += chunk.toString('latin1');
        const end = handshake.indexOf('\r\n\r\n');
        if (end < 0) return;
        this.socket.off('data', onData);
        const head = handshake.slice(0, end);
        if (!head.startsWith('HTTP/1.1 101')) {
          reject(new Error('websocket upgrade refused: ' + head.split('\r\n')[0]));
          return;
        }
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
      const b1 = this.buffer[1];
      let len = b1 & 0x7f;
      let offset = 2;
      if (len === 126) { if (this.buffer.length < 4) return; len = this.buffer.readUInt16BE(2); offset = 4; }
      else if (len === 127) { if (this.buffer.length < 10) return; len = Number(this.buffer.readBigUInt64BE(2)); offset = 10; }
      if (this.buffer.length < offset + len) return;
      const payload = this.buffer.subarray(offset, offset + len);
      this.buffer = this.buffer.subarray(offset + len);
      const text = payload.toString('utf8');
      const waiter = this.waiters.shift();
      if (waiter) waiter.resolve(text);
      else this.frames.push(text);
    }
  }

  send(text) {
    const payload = Buffer.from(text, 'utf8');
    const mask = randomBytes(4);
    let header;
    if (payload.length < 126) header = Buffer.from([0x81, 0x80 | payload.length]);
    else if (payload.length < 65536) {
      header = Buffer.alloc(4); header[0] = 0x81; header[1] = 0x80 | 126; header.writeUInt16BE(payload.length, 2);
    } else {
      header = Buffer.alloc(10); header[0] = 0x81; header[1] = 0x80 | 127; header.writeBigUInt64BE(BigInt(payload.length), 2);
    }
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
  if (!found) throw new Error('Chrome or Edge is required; none of the usual paths exists.');
  return found;
}

const exe = findChrome();
const debugPort = 9422 + (process.pid % 200);
const profile = `${process.env.TEMP ?? '/tmp'}/ui-idle-${process.pid}`;
const chrome = spawn(exe, [
  '--headless=new', `--remote-debugging-port=${debugPort}`, '--no-first-run', '--no-default-browser-check',
  '--disable-gpu', `--user-data-dir=${profile}`, 'about:blank',
], { stdio: 'ignore' });

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

async function browserEndpoint() {
  for (let attempt = 0; attempt < 40; attempt++) {
    try {
      const res = await fetch(`http://127.0.0.1:${debugPort}/json/list`);
      const list = await res.json();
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
const events = [];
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
    } else if (message.method) {
      events.push(message);
    }
  }
})();
const send = (method, params = {}) => new Promise((resolve, reject) => {
  const id = ++seq;
  waiting.set(id, { resolve, reject });
  ws.send(JSON.stringify({ id, method, params }));
});
const evaluate = async expression => {
  const result = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
  if (result.exceptionDetails) {
    const description = result.exceptionDetails.exception?.description ?? result.exceptionDetails.text;
    throw new Error(description);
  }
  return result.result.value;
};

await send('Page.enable');
await send('Network.enable');
await send('Emulation.setDeviceMetricsOverride', { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/` });
// Storage is origin-scoped: writing it before the navigation commits throws a
// SecurityError on about:blank, so wait for the real document first.
for (let attempt = 0; attempt < 40; attempt++) {
  const ready = await evaluate(`location.port === ${JSON.stringify(String(port))} && document.readyState !== 'loading'`).catch(() => false);
  if (ready) break;
  await sleep(250);
}
await evaluate(`sessionStorage.setItem('gateway.console.admin', ${JSON.stringify(token)});
  localStorage.setItem('gateway.console.theme', 'dark');
  localStorage.setItem('gateway.console.language', 'zh');`);
// The console reads the token when it boots, so the document has to be reloaded:
// a hash-only navigation would keep the login screen mounted and every count
// below would be a measurement of that screen.
await send('Page.reload');
await sleep(2000);
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/#activity` });
await sleep(2500);
const signedIn = await evaluate(`!document.body.innerText.includes('连接到网关')`);
if (!signedIn) {
  console.error('FAIL: the console is still on the token screen; nothing below would be meaningful.');
  ws.close(); chrome.kill(); process.exit(2);
}

/** Gateway calls the browser made since `from`, grouped by path. */
function callsSince(from) {
  const rows = events.filter(event => event.method === 'Network.requestWillBeSent' && event.params.request.url.includes('/api/v1/'));
  const slice = rows.slice(from);
  const byPath = new Map();
  for (const row of slice) {
    const path = new URL(row.params.request.url).pathname;
    byPath.set(path, (byPath.get(path) ?? 0) + 1);
  }
  return { total: slice.length, rows, byPath };
}

if (process.env.UI_IDLE_DEBUG) {
  const methods = new Map();
  for (const event of events) methods.set(event.method, (methods.get(event.method) ?? 0) + 1);
  console.log('debug: events by method', [...methods.entries()].map(([m, c]) => `${m}=${c}`).join(' '));
  console.log('debug: location', await evaluate('location.href'));
  console.log('debug: body starts', (await evaluate('document.body.innerText.slice(0,120)')).replace(/\n/g, ' | '));
  console.log('debug: sessionStorage token set?', await evaluate('!!sessionStorage.getItem("gateway.console.admin")'));
}

async function measure(label, waitAfterNavigateMs = 4000) {
  await sleep(waitAfterNavigateMs);
  const from = events.filter(event => event.method === 'Network.requestWillBeSent' && event.params.request.url.includes('/api/v1/')).length;
  await sleep(windowMs);
  const result = callsSince(from);
  const detail = [...result.byPath.entries()].map(([path, count]) => `${path} ×${count}`).join(', ') || 'none';
  console.log(`${label}: ${result.total} request(s) in ${windowMs / 1000}s — ${detail}`);
  return result.total;
}

// 1) Activity is on screen: its OTLP poll (5 s) and any refetch should be visible.
const visible = await measure(`while #activity is on screen`);

// 2) Navigate away. The page stays mounted (drafts survive) but must go quiet.
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/#keys` });
const away = await measure(`while #keys is on screen (activity mounted, hidden)`);

// 3) Back to Activity: polling resumes without a reload.
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/#activity` });
const returned = await measure(`after returning to #activity`);

// 4) Live SSE: switch it on, confirm the stream request exists, leave, confirm it
//    closed rather than reconnecting in the background.
await evaluate(`document.querySelector('[data-testid="activity-live-toggle"]')?.click();`);
await sleep(2500);
const streamOpen = events.filter(event => event.method === 'Network.requestWillBeSent' && event.params.request.url.includes('/requests/stream')).length;
const streamClosed = events.filter(event => event.method === 'Network.loadingFailed' && event.params.errorText && event.params.blockedReason === undefined).length;
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/#keys` });
await sleep(3000);
const streamAfterLeave = events.filter(event => event.method === 'Network.requestWillBeSent' && event.params.request.url.includes('/requests/stream')).length;
console.log(`live stream: opened ${streamOpen} time(s); after leaving activity it opened ${streamAfterLeave - streamOpen} more (expected 0); network failures seen ${streamClosed}`);

const ok = away === 0 && returned > 0 && streamAfterLeave - streamOpen === 0;
console.log(ok ? 'PASS: hidden pages stop polling; returning resumes it.' : 'FAIL: a hidden page is still polling.');
ws.close();
chrome.kill();
process.exit(ok ? 0 : 1);
