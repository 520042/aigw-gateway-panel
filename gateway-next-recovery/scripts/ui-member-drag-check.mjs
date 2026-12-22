// Member reordering in the real console (not jsdom).
//
//   ADMIN_TOKEN=<admin token> BASE=http://127.0.0.1:18815 \
//     FOUND=auto-deepseek-v4.1-flash GROUP=steady SHOTS=<dir> \
//     node scripts/ui-member-drag-check.mjs
//
// Two claims are checked against a running gateway:
//   1. a group of the operator's reorders its members by dragging one onto
//      another, without saving (the draft is cancelled, the stored order stays);
//   2. a read-only found group cannot be saved, but dragging a member opens a
//      draft of the operator's own in exactly that order.
// HTML5 drag events are dispatched inside the page: React listens on the root
// and only needs bubbling native events, and headless Chrome has no pointer
// drag that produces dataTransfer without Input.dispatchDragEvent interception.
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const token = process.env.ADMIN_TOKEN;
const base = process.env.BASE ?? 'http://127.0.0.1:18815';
const foundName = process.env.FOUND ?? 'auto-deepseek-v4.1-flash';
const groupName = process.env.GROUP ?? 'steady';
const out = process.env.SHOTS ?? join(process.env.TEMP ?? '/tmp', 'gw-drag');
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
  `--user-data-dir=${join(process.env.TEMP ?? '/tmp', 'gw-drag-' + process.pid)}`,
  '--window-size=1440,1000', 'about:blank',
], { stdio: 'ignore' });
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

let wsUrl;
for (let i = 0; i < 40; i += 1) {
  try {
    const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
    const page = list.find(entry => entry.type === 'page');
    if (page?.webSocketDebuggerUrl) { wsUrl = page.webSocketDebuggerUrl; break; }
  } catch { /* chrome still starting */ }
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
    errors.push((message.params.exceptionDetails?.exception?.description ?? message.params.exceptionDetails?.text ?? '').slice(0, 200));
  }
  if (message.method === 'Runtime.consoleAPICalled' && message.params.type === 'error') {
    errors.push((message.params.args ?? []).map(arg => arg.value ?? arg.description ?? '').join(' ').slice(0, 200));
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
  const result = await send('Page.captureScreenshot', { format: 'png' });
  writeFileSync(join(out, name), Buffer.from(result.data, 'base64'));
};

await send('Page.enable');
await send('Runtime.enable');
await send('Emulation.setDeviceMetricsOverride', { width: 1440, height: 1000, deviceScaleFactor: 1, mobile: false });
await send('Page.navigate', { url: `${base}/app/` });
await sleep(1200);
// The console keeps its admin token in sessionStorage and reads it once, when
// its module loads. Writing the token and then only changing the hash would
// leave the already-loaded module with an empty token, so reload for real.
await evaluate(`sessionStorage.setItem('gateway.console.admin', ${JSON.stringify(token)})`);
await send('Page.navigate', { url: `${base}/app/#modelGroups` });
await sleep(600);
await send('Page.reload', { ignoreCache: true });
await sleep(2500);

const findings = { base, found: foundName, group: groupName, steps: [], errors };

// Waits for a selector to exist; polling keeps the check independent of how
// long the group query takes on a cold instance.
const waitFor = async (selector, ms = 15000) => {
  const deadline = Date.now() + ms;
  while (Date.now() < deadline) {
    const found = await evaluate(`!!document.querySelector(${JSON.stringify(selector)})`);
    if (found) return true;
    await sleep(200);
  }
  return false;
};
const click = selector => evaluate(`(() => {
  const el = document.querySelector(${JSON.stringify(selector)});
  if (!el) return false;
  el.click();
  return true;
})()`);
// Reads the member rows of one list: the model id and the connection label of
// each row, in document order.
const readRows = container => evaluate(`(() => {
  const root = document.querySelector(${JSON.stringify(container)});
  if (!root) return null;
  return [...root.querySelectorAll('.group-members > li')].map(li => ({
    model: li.querySelector('.mono')?.textContent ?? '',
    label: (li.querySelector('.hint')?.textContent ?? '').replace(/^·\\s*/, ''),
    position: li.querySelector('.group-position')?.textContent ?? '',
  }));
})()`);
// Each drag event is dispatched in its own task: React commits the dragged row
// on the render after `dragstart`, and a `dragover` sent in the same task sees
// `dragAt === null` and declines the drop. The DataTransfer is kept on `window`
// so all three events share one payload across the separate evaluations.
const dragStep = (selector, type) => evaluate(`(() => {
  const el = document.querySelector(${JSON.stringify(selector)});
  if (!el) return 'missing';
  window.__gwDt = window.__gwDt ?? new DataTransfer();
  el.dispatchEvent(new DragEvent(${JSON.stringify(type)}, {
    bubbles: true, cancelable: true, dataTransfer: window.__gwDt,
  }));
  return 'ok';
})()`);
const dragOnto = async (fromSelector, toSelector) => {
  await evaluate('window.__gwDt = new DataTransfer()');
  const started = await dragStep(fromSelector, 'dragstart');
  await sleep(220);
  // The handler writes its own payload; an empty type list means React never
  // ran `dragstart` and the later events would be judged as "no drag in flight".
  const payload = await evaluate('[...(window.__gwDt?.types ?? [])]');
  await dragStep(toSelector, 'dragover');
  await sleep(220);
  await dragStep(toSelector, 'drop');
  await sleep(350);
  return { started, payload };
};

// ---- 1. a found group: dragging a member must open a draft -----------------
if (!await waitFor(`[data-testid="found-head-${foundName}"]`)) {
  // A missing row is either a closed master switch or a page that never
  // rendered; the body text tells the two apart without another run.
  await shot('found-missing.png');
  const text = await evaluate('document.body.innerText.slice(0, 600)');
  throw new Error(`found group not listed: ${foundName}\n--- body ---\n${text}`);
}
await click(`[data-testid="found-head-${foundName}"]`);
if (!await waitFor(`[data-testid="found-member-grip-${foundName}-1"]`)) throw new Error('no member grips on the found group');
const foundBefore = await readRows(`[data-testid="found-body-${foundName}"]`);
const foundDrag = await dragOnto(`[data-testid="found-member-grip-${foundName}-1"]`,
  `[data-testid="found-body-${foundName}"] .group-members > li`);
await shot('found-before-drop.png');
const draftOpened = await waitFor('[data-testid="group-draft"]');
const draftRows = draftOpened ? await readRows('[data-testid="group-draft"]') : null;
// The draft must be editable the same way: a grip on every row, otherwise the
// drag that opened it would be the only reorder the operator ever gets.
const draftGrips = draftOpened
  ? await evaluate(`document.querySelectorAll('[data-testid="group-draft"] .group-members > li .member-grip').length`)
  : 0;
const noticeText = await evaluate(`document.querySelector('[data-testid="group-notice"]')?.textContent ?? ''`);
await shot('found-draft.png');
findings.steps.push({
  step: 'found-group-drag',
  drag: foundDrag,
  before: foundBefore,
  draftOpened,
  draft: draftRows,
  draftGrips,
  notice: noticeText,
  reordered: !!draftRows && JSON.stringify(draftRows.map(row => row.label))
    !== JSON.stringify(foundBefore.map(row => row.label)),
  cancelled: draftOpened
    ? await click('[data-testid="group-draft"] [data-testid="group-cancel"]')
    : null,
});
const draftClosed = await evaluate(`!document.querySelector('[data-testid="group-draft"]')`);
findings.steps[findings.steps.length - 1].draftClosed = draftClosed;

// ---- 2. the operator's own group: dragging a member reorders the draft
if (!await waitFor(`[data-testid="group-head-${groupName}"]`)) throw new Error('group not listed: ' + groupName);
await click(`[data-testid="group-head-${groupName}"]`);
if (!await waitFor(`[data-testid="group-member-grip-1"]`)) throw new Error('no member grips on ' + groupName);
const ownBefore = await readRows(`[data-testid="group-body-${groupName}"]`);
const ownDrag = await dragOnto('[data-testid="group-member-grip-0"]',
  `[data-testid="group-body-${groupName}"] .group-members > li:nth-child(3)`);
await sleep(300);
const ownAfter = await readRows(`[data-testid="group-body-${groupName}"]`);
await shot('own-after-drop.png');
const saveAfterFirstDrag = await evaluate(`!document.querySelector('[data-testid="group-save"]')?.disabled`);
// A second drag has to move the right row: the drop handler reads the dragged
// index from state, and a stale index would silently move the wrong member.
const secondDrag = await dragOnto('[data-testid="group-member-grip-2"]',
  `[data-testid="group-body-${groupName}"] .group-members > li:nth-child(1)`);
await sleep(300);
const afterSecond = await readRows(`[data-testid="group-body-${groupName}"]`);
// No per-row up/down buttons: the grip is the only reorder control, so a row of
// three members must expose exactly one button (remove).
const rowButtons = await evaluate(`[...document.querySelectorAll(
  '[data-testid="group-body-${groupName}"] .group-members > li:first-child button')].length`);
const arrowButtons = await evaluate(`document.querySelectorAll(
  '[data-testid^="group-member-up-"], [data-testid^="group-member-down-"]').length`);
// The group row lost its own pair too; its grip is still there. Not dragged
// here on purpose: a group drop saves the new order immediately, and this check
// must not rewrite the preview instance.
const groupRowArrows = await evaluate(`document.querySelectorAll(
  '[data-testid^="group-up-"], [data-testid^="group-down-"]').length`);
const groupGrip = await evaluate(`!!document.querySelector('[data-testid="group-grip-${groupName}"]')`);
const saveEnabled = await evaluate(`!document.querySelector('[data-testid="group-save"]')?.disabled`);
findings.steps.push({
  step: 'own-group-drag',
  drag: ownDrag,
  before: ownBefore,
  after: ownAfter,
  reordered: JSON.stringify(ownBefore.map(row => row.model)) !== JSON.stringify(ownAfter.map(row => row.model)),
  positions: ownAfter?.map(row => row.position),
  secondDrag,
  secondReordered: JSON.stringify(afterSecond.map(row => row.label))
    !== JSON.stringify(ownAfter.map(row => row.label)),
  rowButtons,
  arrowButtons,
  groupRowArrows,
  groupGrip,
  saveAfterFirstDrag,
  // The second drag returns the list to its stored order on purpose, so Save is
  // expected to be disabled again here — that is the dirty check working.
  saveEnabledAfterSecondDrag: saveEnabled,
  // Cancelled on purpose: this instance is the operator's preview, and the
  // stored order must survive the check.
  cancelled: await click(`[data-testid="group-body-${groupName}"] [data-testid="group-cancel"]`),
});

findings.errors = errors;
console.log(JSON.stringify(findings, null, 2));
ws.close();
child.kill();
