// End-to-end check of the Activity page's CSV export: click the button in a
// real Chrome, let the browser's download manager write the file, then read the
// bytes back. The API can be curled directly, but only this proves the button,
// the Blob hand-off and the download attribute agree.
//
//   ADMIN_TOKEN=<token> BASE=http://127.0.0.1:18815 SHOTS=<dir> \
//     node scripts/activity-export-check.mjs
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const token = process.env.ADMIN_TOKEN;
const base = process.env.BASE ?? 'http://127.0.0.1:18815';
const out = process.env.SHOTS ?? join(process.env.TEMP ?? '/tmp', 'gw-export');
const downloadDir = join(out, 'downloads');
mkdirSync(downloadDir, { recursive: true });
if (!token) throw new Error('ADMIN_TOKEN required');

const chrome = [
  'C:/Program Files/Google/Chrome/Application/chrome.exe',
  'C:/Program Files (x86)/Google/Chrome/Application/chrome.exe',
  'C:/Program Files/Microsoft/Edge/Application/msedge.exe',
].find(existsSync);
const port = 9400 + (process.pid % 150);
const child = spawn(chrome, [
  '--headless=new', `--remote-debugging-port=${port}`, '--no-first-run',
  '--no-default-browser-check', '--disable-gpu',
  `--user-data-dir=${join(process.env.TEMP ?? '/tmp', 'gw-export-' + process.pid)}`,
  '--window-size=1440,1000', 'about:blank',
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

await send('Page.enable');
await send('Runtime.enable');
await send('Browser.setDownloadBehavior', { behavior: 'allow', downloadPath: downloadDir, eventsEnabled: true });
await send('Page.navigate', { url: `${base}/app/` });
await sleep(1200);
await evaluate(`sessionStorage.setItem('gateway.console.admin', ${JSON.stringify(token)})`);
await send('Page.navigate', { url: `${base}/app/#activity` });
await sleep(600);
await send('Page.reload', { ignoreCache: true });
await sleep(2600);

const report = { base, downloadDir, button: null, file: null, firstLine: null, rows: 0, errors: [] };
for (let i = 0; i < 60 && !await evaluate(`!!document.querySelector('[data-testid="activity-export-csv"]')`); i += 1) await sleep(250);
report.button = await evaluate(`(() => {
  const el = document.querySelector('[data-testid="activity-export-csv"]');
  if (!el) return null;
  const r = el.getBoundingClientRect();
  return { text: el.textContent.trim(), disabled: el.disabled, width: Math.round(r.width), height: Math.round(r.height) };
})()`);
const header = await evaluate(`(() => {
  const el = document.querySelector('.page-heading');
  if (!el) return null;
  el.scrollIntoView({ block: 'start' });
  const r = el.getBoundingClientRect();
  return { x: r.x + scrollX, y: r.y + scrollY, w: r.width, h: r.height };
})()`);
if (header) {
  await sleep(200);
  const shot = await send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: true,
    clip: { x: Math.max(0, header.x - 8), y: Math.max(0, header.y - 8), width: header.w + 16, height: header.h + 16, scale: 1 } });
  writeFileSync(join(out, 'activity-heading.png'), Buffer.from(shot.data, 'base64'));
}

await evaluate(`document.querySelector('[data-testid="activity-export-csv"]')?.click()`);
let file = null;
for (let i = 0; i < 40; i += 1) {
  const candidate = join(downloadDir, 'requests.csv');
  if (existsSync(candidate) && statSync(candidate).size > 0) { file = candidate; break; }
  await sleep(250);
}
if (file) {
  const text = readFileSync(file, 'utf8');
  report.file = { path: file, bytes: statSync(file).size };
  report.firstLine = text.split('\n')[0];
  report.rows = text.trim().split('\n').length - 1;
}
report.errors = errors;
console.log(JSON.stringify(report, null, 2));
ws.close();
child.kill();
