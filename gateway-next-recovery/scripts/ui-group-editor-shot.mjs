// Screenshots the group editor in its folded and expanded shape, at 1440 and 390.
//
//   ADMIN_TOKEN=<token> BASE=http://127.0.0.1:18815 GROUP=steady SHOTS=<dir> \
//     node scripts/ui-group-editor-shot.mjs
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const token = process.env.ADMIN_TOKEN;
const base = process.env.BASE ?? 'http://127.0.0.1:18815';
const groupName = process.env.GROUP ?? 'steady';
const out = process.env.SHOTS ?? join(process.env.TEMP ?? '/tmp', 'gw-editor');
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
  `--user-data-dir=${join(process.env.TEMP ?? '/tmp', 'gw-editor-' + process.pid)}`,
  '--window-size=1440,1000', 'about:blank',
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
const evaluate = async (expression) => {
  const result = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
  if (result.exceptionDetails) throw new Error('page: ' + (result.exceptionDetails.exception?.description ?? result.exceptionDetails.text));
  return result.result?.value;
};
const shot = async (name) => {
  const result = await send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: true });
  writeFileSync(join(out, name), Buffer.from(result.data, 'base64'));
};
const waitFor = async (selector, ms = 20000) => {
  const deadline = Date.now() + ms;
  while (Date.now() < deadline) {
    if (await evaluate(`!!document.querySelector(${JSON.stringify(selector)})`)) return true;
    await sleep(200);
  }
  return false;
};

await send('Page.enable');
await send('Runtime.enable');
await send('Emulation.setDeviceMetricsOverride', { width: 1440, height: 1000, deviceScaleFactor: 1, mobile: false });
await send('Page.navigate', { url: `${base}/app/` });
await sleep(1200);
await evaluate(`sessionStorage.setItem('gateway.console.admin', ${JSON.stringify(token)})`);
await send('Page.navigate', { url: `${base}/app/#modelGroups` });
await sleep(600);
await send('Page.reload', { ignoreCache: true });
await sleep(2600);

const report = { base, group: groupName, steps: [], errors };
if (!await waitFor(`[data-testid="group-head-${groupName}"]`)) {
  await shot('missing.png');
  throw new Error('group not listed: ' + groupName + '\n' + await evaluate('document.body.innerText.slice(0,500)'));
}
await evaluate(`document.querySelector('[data-testid="group-head-${groupName}"]').click()`);
await waitFor(`[data-testid="group-block-members"]`);
await sleep(500);

const measure = () => evaluate(`(() => {
  const editor = document.querySelector('.group-editor');
  const advanced = document.querySelector('[data-testid="group-advanced"]');
  const row = document.querySelector('[data-testid="group-${groupName}"]');
  return {
    editorHeight: editor?.getBoundingClientRect().height ?? 0,
    rowHeight: row?.getBoundingClientRect().height ?? 0,
    advancedOpen: advanced?.open ?? null,
    advancedSummary: advanced?.querySelector('summary')?.textContent ?? '',
    descriptionInput: !!document.querySelector('[data-testid="group-description-input"]'),
    controlsVisible: [...document.querySelectorAll('.group-editor input, .group-editor select, .group-editor textarea')]
      .filter(el => el.offsetParent !== null).length,
    controlsTotal: document.querySelectorAll('.group-editor input, .group-editor select, .group-editor textarea').length,
  };
})()`);

report.steps.push({ state: 'folded', measure: await measure() });
await shot('editor-folded-1440.png');

await evaluate(`document.querySelector('[data-testid="group-advanced"] summary').click()`);
await sleep(500);
report.steps.push({ state: 'advanced-open', measure: await measure() });
await shot('editor-advanced-1440.png');

// 390: the same row with the advanced block closed again.
await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 1, mobile: false });
await evaluate(`document.querySelector('[data-testid="group-advanced"]').open = false`);
await sleep(400);
await evaluate(`document.querySelector('[data-testid="group-${groupName}"]').scrollIntoView({ block: 'start' })`);
await sleep(300);
report.steps.push({ state: 'narrow-390', measure: await measure() });
await shot('editor-folded-390.png');

report.errors = errors;
console.log(JSON.stringify(report, null, 2));
ws.close();
child.kill();
