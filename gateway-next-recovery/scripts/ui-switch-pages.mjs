// The `.entity-switch` restyle is one CSS rule shared by four call sites: the
// group row and the found row (covered by ui-group-editor-sections.mjs), plus
// the Providers page and the Plugins page. This script covers the last two: it
// finds the first VISIBLE switch on each page, screenshots the card it sits in
// and a close-up of the switch itself.
//
//   ADMIN_TOKEN=<token> BASE=http://127.0.0.1:18815 SHOTS=<dir> WIDTH=1440 \
//     node scripts/ui-switch-pages.mjs
//
// Two traps, both hit while writing it:
//   * querySelector('.entity-switch') can return one inside a collapsed or
//     off-screen section: its rect is 0×0 and the shot is empty. Filter by
//     offsetParent before measuring.
//   * the Plugins page's first switch is below the fold, so the element becomes
//     measurable only after scrollIntoView; measure after scrolling, not before.
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const token = process.env.ADMIN_TOKEN;
const base = process.env.BASE ?? 'http://127.0.0.1:18815';
const out = process.env.SHOTS ?? join(process.env.TEMP ?? '/tmp', 'gw-switch');
const width = Number(process.env.WIDTH ?? 1440);
const height = Number(process.env.HEIGHT ?? 1000);
mkdirSync(out, { recursive: true });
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
  `--user-data-dir=${join(process.env.TEMP ?? '/tmp', 'gw-sw-' + process.pid)}`,
  `--window-size=${width},${height}`, 'about:blank',
], { stdio: 'ignore' });
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

let wsUrl;
for (let i = 0; i < 40; i += 1) {
  try {
    const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
    const page = list.find(entry => entry.type === 'page');
    if (page?.webSocketDebuggerUrl) { wsUrl = page.webSocketDebuggerUrl; break; }
  } catch { /* still starting */ }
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
await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
await send('Page.navigate', { url: `${base}/app/` });
await sleep(1200);
await evaluate(`sessionStorage.setItem('gateway.console.admin', ${JSON.stringify(token)})`);
await send('Page.navigate', { url: `${base}/app/#providers` });
await sleep(600);
await send('Page.reload', { ignoreCache: true });
await sleep(2600);

const report = { base, viewport: `${width}x${height}`, pages: [], errors };
for (const [name, hash] of [['providers', '#providers'], ['plugins', '#plugins']]) {
  await evaluate(`location.hash = ${JSON.stringify(hash)}`);
  await sleep(1800);
  const found = await evaluate(`(() => {
    const el = [...document.querySelectorAll('.entity-switch')]
      .find(candidate => candidate.offsetParent !== null);
    if (!el) return null;
    el.scrollIntoView({ block: 'center' });
    return true;
  })()`);
  if (!found) {
    report.pages.push({ page: name, skipped: 'no visible .entity-switch' });
    continue;
  }
  await sleep(350);
  const box = await evaluate(`(() => {
    const el = [...document.querySelectorAll('.entity-switch')]
      .find(candidate => candidate.offsetParent !== null);
    const r = el.getBoundingClientRect();
    const card = el.closest('.plugin-card, .installed-card, .entity-head, .card, li, article')
      ?? el.parentElement;
    const c = card.getBoundingClientRect();
    return {
      sw: { x: r.x + scrollX, y: r.y + scrollY, w: r.width, h: r.height },
      card: { x: c.x + scrollX, y: c.y + scrollY, w: c.width, h: c.height },
      checked: !!el.querySelector('input')?.checked,
      title: (card.querySelector('.entity-name, strong, h3, .plugin-card-title')?.textContent ?? '').trim().slice(0, 80),
    };
  })()`);
  const clip = (b, pad) => ({
    x: Math.max(0, b.x - pad), y: Math.max(0, b.y - pad),
    width: Math.max(1, Math.min(4000, b.w + pad * 2)),
    height: Math.max(1, Math.min(4000, b.h + pad * 2)), scale: 1,
  });
  for (const [suffix, b, pad] of [['switch', box.sw, 8], ['card', box.card, 6]]) {
    const shot = await send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: true, clip: clip(b, pad) });
    writeFileSync(join(out, `${name}-${suffix}.png`), Buffer.from(shot.data, 'base64'));
  }
  report.pages.push({
    page: name,
    title: box.title,
    switchBox: `${Math.round(box.sw.w)}x${Math.round(box.sw.h)}`,
    checked: box.checked,
    shots: [`${name}-switch.png`, `${name}-card.png`],
  });
}

report.errors = errors;
console.log(JSON.stringify(report, null, 2));
ws.close();
child.kill();
