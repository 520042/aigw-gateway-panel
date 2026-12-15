#!/usr/bin/env node
// The `free` group: auto-collected members that the operator can still reorder,
// add to and remove from. Runs against the real gateway.
//
//   node scripts/free-group-e2e.mjs --port 18815 --token <admin token> [--shots dir]
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { connect } from 'node:net';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';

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
const profile = `${process.env.TEMP ?? '/tmp'}/free-group-${process.pid}`;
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

await send('Page.enable');
await send('Runtime.enable');
await send('Emulation.setDeviceMetricsOverride', { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/` });
await sleep(1200);
await evaluate(`sessionStorage.setItem('gateway.console.admin', ${JSON.stringify(token)}); localStorage.setItem('gateway.console.theme','dark');`);
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/?fg=1#modelGroups` });
for (let attempt = 0; attempt < 30; attempt++) {
  if (await evaluate(`Boolean(document.querySelector('[data-testid="group-panel"]'))`)) break;
  await sleep(250);
}

const readGroup = () => evaluate(`(() => {
  const row = document.querySelector('[data-testid="group-free"]');
  if (!row) return null;
  const items = [...row.querySelectorAll('[data-testid^="group-free-member-"]')];
  return items.map(li => ({
    model: li.querySelector('.mono')?.textContent ?? '',
    up: Boolean(li.querySelector('[data-testid^="group-free-up-"]')),
    down: Boolean(li.querySelector('[data-testid^="group-free-down-"]')),
    remove: Boolean(li.querySelector('[data-testid^="group-free-remove-"]')),
  }));
})()`);

console.log('free group');
// A large collected group starts folded (112 members would bury the page), so the
// test opens it first. This also proves the fold control exists and works.
const folded = await evaluate(`(() => {
  const toggle = document.querySelector('[data-testid="group-toggle-free"]');
  if (!toggle) return null;
  return { expanded: toggle.getAttribute('aria-expanded'), members: document.querySelectorAll('[data-testid^="group-free-member-"]').length };
})()`);
if (!folded) fail('the free group has no fold toggle');
else {
  folded.expanded === 'false' ? pass('a large free group starts folded') : fail(`the free group started expanded (${folded.expanded})`);
  if (folded.members === 0) pass('a folded group renders no member rows');
  else fail(`a folded group still rendered ${folded.members} rows`);
  await evaluate(`document.querySelector('[data-testid="group-toggle-free"]').click()`);
  await sleep(500);
}
const initial = await readGroup();
if (!initial) fail('the free group row is missing on the models page');
else if (!initial.length) fail('the free group has no members — automatic collection did not run');
else {
  pass(`the free group shows ${initial.length} collected members`);
  // Every member must be operable: order and removal are what the operator asked for.
  if (initial.every(item => item.up && item.down && item.remove)) {
    pass('every member offers move-up, move-down and remove');
  } else {
    fail(`some member is missing a control: ${JSON.stringify(initial[0])}`);
  }
  await shoot('40-free-group');

  // Reorder: moving the second member up must swap the first two labels.
  const before = initial.map(item => item.model);
  await evaluate(`document.querySelector('[data-testid="group-free-up-1"]').click()`);
  await sleep(1200);
  const after = (await readGroup() ?? []).map(item => item.model);
  if (after[0] === before[1] && after[1] === before[0]) {
    pass(`moving up swaps positions (${before[0]} ↔ ${before[1]})`);
  } else {
    fail(`reorder did not take effect: ${JSON.stringify({ before: before.slice(0, 2), after: after.slice(0, 2) })}`);
  }
  await shoot('41-free-reordered');

  // Move it back so the test leaves the operator's order as it found it.
  await evaluate(`document.querySelector('[data-testid="group-free-down-0"]').click()`);
  await sleep(1200);
  const restored = (await readGroup() ?? []).map(item => item.model);
  restored[0] === before[0] ? pass('moving down restores the original order') : fail(`order not restored: ${JSON.stringify(restored.slice(0, 2))}`);
}

console.log(`\n${failures === 0 ? 'PASS' : 'FAIL'}: ${failures} failed assertion(s)`);
chrome.kill();
ws.close();
process.exit(failures ? 1 : 0);
