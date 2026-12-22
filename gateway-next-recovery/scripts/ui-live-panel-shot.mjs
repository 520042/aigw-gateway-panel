// Per-block screenshots of the Activity page's live progress panel. The panel
// only renders while the "Live" toggle is on, so the script turns it on first.
//
//   ADMIN_TOKEN=<token> BASE=http://127.0.0.1:18815 SHOTS=<dir> \
//     node scripts/ui-live-panel-shot.mjs
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const token = process.env.ADMIN_TOKEN;
const base = process.env.BASE ?? 'http://127.0.0.1:18815';
const out = process.env.SHOTS ?? join(process.env.TEMP ?? '/tmp', 'gw-live');
const width = Number(process.env.WIDTH ?? 1440);
const height = Number(process.env.HEIGHT ?? 1000);
mkdirSync(out, { recursive: true });
if (!token) throw new Error('ADMIN_TOKEN required');

const chrome = [
  'C:/Program Files/Google/Chrome/Application/chrome.exe',
  'C:/Program Files (x86)/Google/Chrome/Application/chrome.exe',
  'C:/Program Files/Microsoft/Edge/Application/msedge.exe',
].find(existsSync);
const port = 9600 + (process.pid % 200);
const child = spawn(chrome, [
  '--headless=new', `--remote-debugging-port=${port}`, '--no-first-run',
  '--no-default-browser-check', '--disable-gpu',
  `--user-data-dir=${join(process.env.TEMP ?? '/tmp', 'gw-live-' + process.pid)}`,
  `--window-size=${width},${height}`, 'about:blank',
], { stdio: 'ignore' });
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

let wsUrl;
for (let i = 0; i < 40; i += 1) {
  try {
    const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
    const page = list.find(entry => entry.type === 'page');
    if (page?.webSocketDebuggerUrl) { wsUrl = page.webSocketDebuggerUrl; break; }
  } catch { /* starting */ }
  await sleep(250);
}
if (!wsUrl) throw new Error('no page target');
const ws = new WebSocket(wsUrl);
await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = () => reject(new Error('ws error')); });
let seq = 0;
const waiting = new Map();
const errors = [];
ws.onmessage = event => {
  const message = JSON.parse(event.data);
  if (message.id && waiting.has(message.id)) {
    const { resolve, reject } = waiting.get(message.id);
    waiting.delete(message.id);
    message.error ? reject(new Error(JSON.stringify(message.error))) : resolve(message.result);
    return;
  }
  if (message.method === 'Runtime.exceptionThrown') {
    errors.push((message.params.exceptionDetails?.exception?.description ?? '').slice(0, 200));
  }
};
const send = (method, params = {}) => new Promise((resolve, reject) => {
  const id = ++seq;
  const timer = setTimeout(() => { waiting.delete(id); reject(new Error('cdp timeout: ' + method)); }, 25000);
  waiting.set(id, {
    resolve: value => { clearTimeout(timer); resolve(value); },
    reject: error => { clearTimeout(timer); reject(error); },
  });
  ws.send(JSON.stringify({ id, method, params }));
});
const evaluate = async expression => {
  const result = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
  if (result.exceptionDetails) throw new Error('page: ' + (result.exceptionDetails.exception?.description ?? result.exceptionDetails.text));
  return result.result?.value;
};
const clipOf = async selector => evaluate(`(() => {
  const el = document.querySelector(${JSON.stringify(selector)});
  if (!el) return null;
  el.scrollIntoView({ block: 'start' });
  const r = el.getBoundingClientRect();
  return { x: r.x + scrollX, y: r.y + scrollY, w: r.width, h: r.height };
})()`);
const shoot = async (selector, name) => {
  const clip = await clipOf(selector);
  if (!clip || clip.w < 1 || clip.h < 1) return { name, skipped: true };
  await sleep(150);
  const shot = await send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: true,
    clip: { x: Math.max(0, clip.x - 8), y: Math.max(0, clip.y - 8), width: clip.w + 16, height: clip.h + 16, scale: 1 } });
  writeFileSync(join(out, `${name}.png`), Buffer.from(shot.data, 'base64'));
  return { name, width: Math.round(clip.w), height: Math.round(clip.h) };
};

await send('Page.enable');
await send('Runtime.enable');
await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
await send('Page.navigate', { url: `${base}/app/` });
await sleep(1200);
await evaluate(`sessionStorage.setItem('gateway.console.admin', ${JSON.stringify(token)})`);
await send('Page.navigate', { url: `${base}/app/#activity` });
await sleep(800);
await send('Page.reload', { ignoreCache: true });
await sleep(2600);

const report = { width, shots: [], heading: null, toggle: null, state: null, errors: [] };
for (let i = 0; i < 60 && !await evaluate(`!!document.querySelector('[data-testid="activity-live-toggle"]')`); i += 1) await sleep(250);

report.heading = await shoot('.page-heading', 'heading-before');
report.toggle = await evaluate(`(() => {
  const el = document.querySelector('[data-testid="activity-live-toggle"]');
  if (!el) return null;
  const r = el.getBoundingClientRect();
  return { text: el.textContent.trim(), pressed: el.getAttribute('aria-pressed'), width: Math.round(r.width), height: Math.round(r.height) };
})()`);
await evaluate(`document.querySelector('[data-testid="activity-live-toggle"]')?.click()`);
// Wait until the panel has received its first snapshot (the toggle dot turns live).
for (let i = 0; i < 40; i += 1) {
  const state = await evaluate(`(() => {
    const dot = document.querySelector('.live-toggle-dot');
    const panel = document.querySelector('[data-testid="live-requests"]');
    return { dot: dot ? dot.className : '', panel: !!panel, text: panel ? panel.textContent.slice(0, 60) : '' };
  })()`);
  if (state.dot.includes('live-toggle-live')) { report.state = state; break; }
  await sleep(250);
}
report.shots.push(await shoot('.page-heading', 'heading-live'));
report.shots.push(await shoot('[data-testid="live-requests"]', 'live-panel'));
report.errors = errors;
console.log(JSON.stringify(report, null, 2));
ws.close();
child.kill();
