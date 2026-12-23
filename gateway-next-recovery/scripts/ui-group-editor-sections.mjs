// Per-section screenshots of one group's row: every block is clipped to its own
// box instead of reading one tall page shot.
//
//   ADMIN_TOKEN=<token> BASE=http://127.0.0.1:18815 GROUP=steady SHOTS=<dir> \
//     WIDTH=1440 node scripts/ui-group-editor-sections.mjs
//
// A whole-page screenshot makes a 12px control indistinguishable from noise; the
// point of this pass is to look at each block the editor was split into (members,
// advanced summary, each advanced sub-section, the action row) and at the found
// group area, one image each.
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const token = process.env.ADMIN_TOKEN;
const base = process.env.BASE ?? 'http://127.0.0.1:18815';
const groupName = process.env.GROUP ?? 'steady';
const width = Number(process.env.WIDTH ?? 1440);
const height = Number(process.env.HEIGHT ?? 1000);
const out = process.env.SHOTS ?? join(process.env.TEMP ?? '/tmp', 'gw-sections');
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
  `--user-data-dir=${join(process.env.TEMP ?? '/tmp', 'gw-sections-' + process.pid)}`,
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
const evaluate = async (expression) => {
  const result = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
  if (result.exceptionDetails) throw new Error('page: ' + (result.exceptionDetails.exception?.description ?? result.exceptionDetails.text));
  return result.result?.value;
};
const waitFor = async (selector, ms = 20000) => {
  const deadline = Date.now() + ms;
  while (Date.now() < deadline) {
    if (await evaluate(`!!document.querySelector(${JSON.stringify(selector)})`)) return true;
    await sleep(200);
  }
  return false;
};

/** Clip one element; the box is taken in page coordinates so a scrolled row is
 *  captured whole rather than cut at the viewport edge. */
const shoot = async (selector, name, pad = 8) => {
  const box = await evaluate(`(() => {
    const el = document.querySelector(${JSON.stringify(selector)});
    if (!el) return null;
    el.scrollIntoView({ block: 'center' });
    const r = el.getBoundingClientRect();
    return { x: r.x + scrollX, y: r.y + scrollY, width: r.width, height: r.height };
  })()`);
  if (!box || !box.width || !box.height) return { name, selector, skipped: 'not rendered' };
  await sleep(160);
  const clip = {
    x: Math.max(0, box.x - pad), y: Math.max(0, box.y - pad),
    width: Math.min(4000, box.width + pad * 2), height: Math.min(4000, box.height + pad * 2),
    scale: 1,
  };
  const result = await send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: true, clip });
  writeFileSync(join(out, `${name}.png`), Buffer.from(result.data, 'base64'));
  return { name, selector, width: Math.round(box.width), height: Math.round(box.height) };
};

await send('Page.enable');
await send('Runtime.enable');
await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
await send('Page.navigate', { url: `${base}/app/` });
await sleep(1200);
await evaluate(`sessionStorage.setItem('gateway.console.admin', ${JSON.stringify(token)})`);
await send('Page.navigate', { url: `${base}/app/#modelGroups` });
await sleep(600);
await send('Page.reload', { ignoreCache: true });
await sleep(2600);

const report = { base, group: groupName, viewport: `${width}x${height}`, shots: [], errors };
const g = `[data-testid="group-${groupName}"]`;
if (!await waitFor(`${g} [data-testid="group-head-${groupName}"]`)) {
  throw new Error('group not listed: ' + groupName + '\n' + await evaluate('document.body.innerText.slice(0,400)'));
}

// The found-group area is what the page shows before any of the operator's rows.
report.shots.push(await shoot('[data-testid="group-section-auto"] .group-section-head', 'found-head'));
report.shots.push(await shoot('[data-testid="group-section-auto"] [data-testid^="found-group-"]', 'found-first-row'));

// Closed row: the whole row box, so the switch is not clipped at the edge, plus
// a close-up of the switch itself — it is a CSS-drawn control, not a checkbox.
report.shots.push(await shoot(g, 'row-closed', 4));
report.shots.push(await shoot(`${g} .entity-switch`, 'row-switch', 6));

await evaluate(`document.querySelector('${g} [data-testid="group-head-${groupName}"]').click()`);
await waitFor(`${g} [data-testid="group-block-members"]`);
await sleep(400);

report.shots.push(await shoot(`${g} .group-editor > .group-block:nth-of-type(1) .group-block-head`, 'block-members-head'));
report.shots.push(await shoot(`${g} .group-block:not(.group-block-advanced)`, 'block-members-full'));
report.shots.push(await shoot(`${g} .group-members > li:first-child`, 'member-row'));
report.shots.push(await shoot(`${g} .group-add`, 'member-add'));
report.shots.push(await shoot(`${g} [data-testid="group-advanced"] > summary`, 'advanced-summary'));
report.shots.push(await shoot(`${g} .group-actions`, 'action-row'));

// Expanded: each advanced sub-section on its own.
await evaluate(`document.querySelector('${g} [data-testid="group-advanced"] summary').click()`);
await sleep(500);
const subs = [
  ['affinity', `${g} [data-testid="group-affinity"]`],
  ['patterns', `${g} [data-testid="group-patterns"]`],
  ['nested', `${g} [data-testid="group-nested"]`],
  ['tiers', `${g} [data-testid="group-tiers"]`],
  ['accounts', `${g} [data-testid="group-accounts"]`],
  ['keys', `${g} [data-testid="group-keys"]`],
  ['rules', `${g} [data-testid="group-rules"]`],
];
for (const [name, selector] of subs) report.shots.push(await shoot(selector, `advanced-${name}`, 6));
report.shots.push(await shoot(`${g} [data-testid="group-advanced"]`, 'advanced-full', 6));

// The row's own controls, below the editor: plan panel and share/copy.
report.shots.push(await shoot(`${g} > .group-actions, ${g} .group-share, ${g} .plan-panel`, 'row-footer'));

report.errors = errors;
console.log(JSON.stringify(report, null, 2));
ws.close();
child.kill();
