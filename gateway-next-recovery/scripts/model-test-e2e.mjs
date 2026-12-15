#!/usr/bin/env node
// Per-model test buttons and their latency, in a real browser.
//
//   node scripts/model-test-e2e.mjs --port 18815 --token <admin token> --shots <dir>
//
// Checks three things the operator asked for by name: the model list is folded,
// each model row carries its own test button, and a completed test shows the
// measured latency on that row.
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
const profile = `${process.env.TEMP ?? '/tmp'}/model-test-${process.pid}`;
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

let failures = 0;
const fail = message => { console.log(`  FAIL ${message}`); failures++; };
const pass = message => console.log(`  ok   ${message}`);
async function shoot(name) {
  if (!shots) return;
  const { data } = await send('Page.captureScreenshot', { format: 'png' });
  writeFileSync(`${shots}/${name}.png`, Buffer.from(data, 'base64'));
}

// Confirm dialogs are auto-accepted, like an operator clicking OK.
onEvent = message => {
  if (message.method === 'Page.javascriptDialogOpening') {
    void send('Page.handleJavaScriptDialog', { accept: true }).catch(() => {});
  }
};

await send('Page.enable');
await send('Runtime.enable');
await send('Emulation.setDeviceMetricsOverride', { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/` });
await sleep(1200);
await evaluate(`sessionStorage.setItem('gateway.console.admin', ${JSON.stringify(token)}); localStorage.setItem('gateway.console.theme','dark');`);
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/?mt=1#sources` });
for (let attempt = 0; attempt < 30; attempt++) {
  if (await evaluate(`Boolean(document.querySelector('[data-testid="source-add"]'))`)) break;
  await sleep(250);
}

console.log('model list');
const details = await evaluate(`(() => {
  const rows = [...document.querySelectorAll('details[data-testid^="source-models-"]')];
  return rows.map(row => ({
    id: row.getAttribute('data-testid'),
    open: row.hasAttribute('open'),
    hasHeadingTest: Boolean(row.querySelector('[data-testid^="source-test-"]')),
    modelRows: row.querySelectorAll('[data-testid^="model-row-"]').length,
  }));
})()`);
if (!details.length) fail('no source shows a model panel');
else {
  const first = details[0];
  !first.open ? pass('the model panel starts folded') : fail('the model panel was already open');
  first.hasHeadingTest ? pass('the panel heading carries the source-level test button') : fail('no test button on the heading');
  await shoot('50-models-folded');

  // Open the first panel and look at one row. Selected by index: the test id carries
  // a source id whose characters break an inline attribute selector.
  await evaluate(`document.querySelectorAll('details[data-testid^="source-models-"]')[0].querySelector('summary').click()`);
  await sleep(400);
  const row = await evaluate(`(() => {
    const panel = document.querySelectorAll('details[data-testid^="source-models-"]')[0];
    const row = panel.querySelector('[data-testid^="model-row-"]');
    if (!row) return null;
    const model = row.getAttribute('data-testid').replace(/^model-row-[^-]+-/, '');
    return {
      model,
      total: panel.querySelectorAll('[data-testid^="model-row-"]').length,
      hasTest: Boolean(row.querySelector('[data-testid^="model-test-"]')),
      hasLatency: Boolean(row.querySelector('[data-testid^="model-latency-"]')),
    };
  })()`);
  if (!row) fail('the opened panel shows no model rows');
  else {
    pass(`the panel lists ${row.total} model rows`);
    row.hasTest ? pass(`model ${row.model} has its own test button`) : fail(`model ${row.model} has no test button`);
    !row.hasLatency ? pass('no latency is shown before the model is tested') : fail('a latency appeared before any test');
    await shoot('51-models-open');

    // Run one test and expect a latency (or an explicit failure) on that row.
    const target = await evaluate(`(() => {
      const panel = document.querySelectorAll('details[data-testid^="source-models-"]')[0];
      const row = panel.querySelector('[data-testid^="model-row-"]');
      return row ? row.getAttribute('data-testid') : null;
    })()`);
    await evaluate(`(() => {
      const panel = document.querySelectorAll('details[data-testid^="source-models-"]')[0];
      panel.querySelector('[data-testid^="model-test-"]').click();
      return true;
    })()`);
    let outcome = null;
    for (let attempt = 0; attempt < 40; attempt++) {
      await sleep(500);
      outcome = await evaluate(`(() => {
        const el = document.querySelector('[data-testid^="model-latency-"]');
        return el ? { text: el.textContent.trim(), failed: el.className.includes('failed') } : null;
      })()`);
      if (outcome) break;
    }
    if (!outcome) fail(`testing ${target} produced no visible result`);
    else if (outcome.failed) pass(`testing ${target} reported a failure instead of a number`);
    else if (/\d+\s*ms/.test(outcome.text)) pass(`testing ${target} showed a latency (${outcome.text})`);
    else fail(`unexpected result text: ${outcome.text}`);
    await shoot('52-model-tested');
  }
}

console.log('sync control');
// A platform with no model-list endpoint cannot sync, so the console must not
// offer a live button for it. Asserted by behaviour, not by reading the label:
// a fixed-catalogue source must have a disabled sync, a fetchable one must not.
const syncState = await evaluate(`(() => {
  const cards = [...document.querySelectorAll('[data-testid^="source-src_"]')];
  return cards.map(card => {
    const id = card.getAttribute('data-testid').replace(/^source-/, '');
    const sync = card.querySelector('[data-testid="source-sync-' + id + '"]');
    return { id, hasSync: Boolean(sync), disabled: sync ? sync.disabled : null, reason: sync ? (sync.getAttribute('title') || '') : '' };
  });
})()`);
const disabledSync = syncState.filter(card => card.disabled === true);
const liveSync = syncState.filter(card => card.disabled === false);
if (disabledSync.length) {
  pass(`${disabledSync.length} fixed-catalogue source(s) show a disabled sync`);
  disabledSync.every(card => card.reason.length > 0)
    ? pass('a disabled sync explains why it is disabled')
    : fail(`a disabled sync has no explanation: ${JSON.stringify(disabledSync.find(card => !card.reason))}`);
} else {
  console.log('  note no fixed-catalogue source is configured, so that branch is unproven here');
}
liveSync.length
  ? pass(`${liveSync.length} fetchable source(s) keep an enabled sync button`)
  : console.log('  note every configured source has a fixed catalogue');

console.log(`\n${failures === 0 ? 'PASS' : 'FAIL'}: ${failures} failed assertion(s)`);
chrome.kill();
ws.close();
process.exit(failures ? 1 : 0);
