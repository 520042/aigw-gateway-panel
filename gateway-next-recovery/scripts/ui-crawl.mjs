// Exhaustive UI click crawl (v6).
//
//   ADMIN_TOKEN=<admin token> BASE=http://127.0.0.1:18815 SHOTS=<dir> \
//     PAGES=providers,plugins,modelGroups BUDGET_MS=300000 node scripts/ui-crawl.mjs
//
// It clicks every visible control on each page once, screenshots whatever
// dialog/drawer/menu opens and dismisses it, records console errors and page
// exceptions, and prints one JSON line per page. Run it against a preview
// instance whose data directory is a throwaway copy: toggles and confirm boxes
// are really exercised (confirmations are cancelled, not accepted).
//
// State model that survives React re-renders:
//   * the Node side owns the `seen` set (keys = tag | testid | text | ancestor testid)
//   * every step asks the page for the first visible control whose key is not seen
//   * if a click shrinks the control list (filter, tab, expand), the page is
//     reloaded so the full list comes back; `seen` is not affected by reloads
//   * dialogs / drawers / menus are screenshotted and dismissed
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const token = process.env.ADMIN_TOKEN;
const base = process.env.BASE ?? 'http://127.0.0.1:18815';
const out = process.env.SHOTS ?? join(process.env.TEMP ?? '/tmp', 'gw-crawl6');
mkdirSync(out, { recursive: true });
if (!token) throw new Error('ADMIN_TOKEN required');

const chrome = ['C:/Program Files/Google/Chrome/Application/chrome.exe', 'C:/Program Files (x86)/Google/Chrome/Application/chrome.exe', 'C:/Program Files/Microsoft/Edge/Application/msedge.exe'].find(existsSync);
const port = 9400 + (process.pid % 150);
const child = spawn(chrome, ['--headless=new', `--remote-debugging-port=${port}`, '--no-first-run', '--no-default-browser-check', '--disable-gpu', `--user-data-dir=${join(process.env.TEMP ?? '/tmp', 'gw-crawl6-' + process.pid)}`, '--window-size=1440,900', 'about:blank'], { stdio: 'ignore' });
const sleep = ms => new Promise(r => setTimeout(r, ms));

let wsUrl;
for (let i = 0; i < 40; i++) {
  try { const l = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json(); const p = l.find(e => e.type === 'page'); if (p?.webSocketDebuggerUrl) { wsUrl = p.webSocketDebuggerUrl; break; } } catch { /* wait */ }
  await sleep(250);
}
if (!wsUrl) throw new Error('no page target');
const ws = new WebSocket(wsUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = () => rej(new Error('ws error')); });
let seq = 0;
const waiting = new Map();
const errors = [];
ws.onmessage = ev => {
  const m = JSON.parse(ev.data);
  if (m.id && waiting.has(m.id)) { const { resolve, reject } = waiting.get(m.id); waiting.delete(m.id); m.error ? reject(new Error(JSON.stringify(m.error))) : resolve(m.result); return; }
  if (m.method === 'Runtime.exceptionThrown') errors.push({ kind: 'exception', text: (m.params.exceptionDetails?.exception?.description ?? m.params.exceptionDetails?.text ?? '').slice(0, 160) });
  if (m.method === 'Runtime.consoleAPICalled' && m.params.type === 'error') errors.push({ kind: 'console', text: (m.params.args ?? []).map(a => a.value ?? a.description ?? '').join(' ').slice(0, 160) });
};
const send = (method, params = {}) => new Promise((resolve, reject) => { const id = ++seq; waiting.set(id, { resolve, reject }); ws.send(JSON.stringify({ id, method, params })); });
const evaluate = async expression => { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }); if (r.exceptionDetails) throw new Error(r.exceptionDetails.text); return r.result.value; };
const shoot = async name => { try { const { data } = await send('Page.captureScreenshot', { format: 'jpeg', quality: 55 }); writeFileSync(join(out, name + '.jpg'), Buffer.from(data, 'base64')); } catch { /* ignore */ } };

await send('Page.enable');
await send('Runtime.enable');
await send('Emulation.setDeviceMetricsOverride', { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
await send('Page.addScriptToEvaluateOnNewDocument', { source: `try { sessionStorage.setItem('gateway.console.admin', ${JSON.stringify(token)}); } catch (e) {}` });

const pages = process.env.PAGES ? process.env.PAGES.split(',') : ['providers', 'plugins', 'modelGroups'];
const SKIP = /退出登录|Log out|下载|Download|跳至主要内容|Skip to main content/i;

// Injected page function: builds the candidate list and either clicks the first
// unseen control or reports that nothing is left. `seen` is passed in from Node.
const STEP = (seen) => `(() => {
  const seen = new Set(${JSON.stringify(seen)});
  const skip = ${SKIP.toString()};
  const sel = 'button, [role="tab"], [role="switch"], summary, select, a[href^="#"], input[type="checkbox"], [data-testid^="connection-more-"], [data-testid$="-toggle"]';
  const routes = ['#overview','#providers','#plugins','#modelGroups','#keys','#activity'];
  const els = [...document.querySelectorAll(sel)];
  let total = 0;
  const cands = [];
  for (const el of els) {
    const r = el.getBoundingClientRect();
    const s = getComputedStyle(el);
    if (r.width <= 2 || r.height <= 2 || s.visibility === 'hidden' || s.display === 'none' || el.disabled) continue;
    const href = el.getAttribute('href') || '';
    if (el.tagName === 'A' && routes.includes(href)) continue;
    const anchor = el.closest('a[href]');
    if (anchor && !(anchor.getAttribute('href') || '').startsWith('#')) continue;
    const testid = el.getAttribute('data-testid') || '';
    if (testid.startsWith('nav-')) continue;
    const text = (el.textContent || '').trim().replace(/\\s+/g, ' ').slice(0, 36);
    if (skip.test(text) || skip.test(testid)) continue;
    const host = el.closest('[data-testid]');
    const hostId = host && host !== el ? (host.getAttribute('data-testid') || '') : '';
    const key = el.tagName + '|' + testid + '|' + text + '|' + hostId;
    total++;
    if (seen.has(key)) continue;
    cands.push({ el, key, tag: el.tagName.toLowerCase(), testid, text });
  }
  if (!cands.length) return { total, left: 0 };
  const c = cands[0];
  c.el.scrollIntoView({ block: 'center' });
  c.el.click();
  return { total, left: cands.length, key: c.key, tag: c.tag, testid: c.testid, text: c.text };
})()`;

const COUNT = `(() => {
  const sel = 'button, [role="tab"], [role="switch"], summary, select, a[href^="#"], input[type="checkbox"], [data-testid^="connection-more-"], [data-testid$="-toggle"]';
  return [...document.querySelectorAll(sel)].filter(el => {
    const r = el.getBoundingClientRect();
    const s = getComputedStyle(el);
    return !(r.width <= 2 || r.height <= 2 || s.visibility === 'hidden' || s.display === 'none' || el.disabled)
      && !(el.getAttribute('data-testid') || '').startsWith('nav-');
  }).length;
})()`;

const summary = [];
for (const [pi, hash] of pages.entries()) {
  const url = `${base}/app/?t=v6${pi}#${hash}`;
  let reload = 0;
  const load = async () => {
    await send('Page.navigate', { url: `${base}/app/?t=v6${pi}&r=${reload++}#${hash}` });
    await sleep(700);
    for (let t = 0; t < 60; t++) { if (await evaluate(COUNT) > 3) break; await sleep(150); }
    await sleep(250);
  };
  await load();
  const seen = new Set();
  const before = errors.length;
  let clicked = 0, overlays = 0, reloads = 0;
  const t0 = Date.now();
  const budget = Number(process.env.BUDGET_MS ?? 240000);
  for (let step = 0; step < 600; step++) {
    if (Date.now() - t0 > budget) { console.log(`  (${hash}) time budget reached after ${clicked} clicks`); break; }
    let res = await evaluate(STEP([...seen]));
    if (!res || res.left === 0) {
      // A filter/tab may have emptied the list: reload restores it. Only if the
      // fresh page has nothing new either is the page really finished.
      reloads++;
      await load();
      res = await evaluate(STEP([...seen]));
      if (!res || res.left === 0) break;
    }
    seen.add(res.key);
    clicked++;
    await sleep(380);
    const state = await evaluate(`(() => ({
      hash: location.hash,
      dialog: !!document.querySelector('dialog[open]'),
      drawer: !!document.querySelector('[data-testid="add-connection-drawer"], .drawer, [data-testid$="-drawer"]'),
      menu: !!document.querySelector('[role="menu"], [data-testid$="-menu"]'),
    }))()`);
    if (state.dialog || state.drawer || state.menu) {
      overlays++;
      await shoot(`${hash}-${String(clicked).padStart(3, '0')}-${(res.testid || res.tag).replace(/[^a-z0-9_-]/gi, '_').slice(0, 24)}`);
      await evaluate(`(() => {
        const close = document.querySelector('[data-testid="drawer-close"], [data-testid="confirm-cancel"], [data-testid="prompt-cancel"], button[aria-label="Close"]');
        if (close) close.click();
        return true;
      })()`);
      await sleep(150);
      await send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 });
      await send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 });
      await sleep(150);
    }
    // list collapsed (filter/tab) or navigated away: reload to restore the full list
    const left = await evaluate(COUNT);
    if (state.hash !== `#${hash}` || left < 4) {
      reloads++;
      await load();
    }
  }
  const row = { page: hash, clicked, overlays, reloads, errors: errors.slice(before).slice(0, 5), secs: Math.round((Date.now() - t0) / 1000) };
  summary.push(row);
  console.log(JSON.stringify(row));
}
writeFileSync(join(out, 'summary.json'), JSON.stringify({ summary, errors }, null, 2));
child.kill();
process.exit(0);
