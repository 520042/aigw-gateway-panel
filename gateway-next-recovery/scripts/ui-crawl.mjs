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
// Every CDP call is bounded: one capture/screenshot that Chrome never answers
// otherwise freezes the whole crawl with no output (seen on a connection-detail
// drawer with a stuck paint). A timeout turns it into a logged finding.
const send = (method, params = {}) => new Promise((resolve, reject) => {
  const id = ++seq;
  const timer = setTimeout(() => { waiting.delete(id); reject(new Error('cdp timeout: ' + method)); }, 25000);
  waiting.set(id, {
    resolve: value => { clearTimeout(timer); resolve(value); },
    reject: error => { clearTimeout(timer); reject(error); },
  });
  ws.send(JSON.stringify({ id, method, params }));
});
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
    let hostId = host && host !== el ? (host.getAttribute('data-testid') || '') : '';
    // Repeated rows carry buttons with identical text ("详情" / "展开") and no
    // per-row test id. Keying them by tag|testid|text|host collapses all 60 rows
    // into ONE candidate and the other 59 are never clicked. The row's own
    // request id / item text is what makes each row button distinct.
    if (!hostId) {
      const row = el.closest('tr');
      if (row) {
        const rid = row.querySelector('code.request-id');
        hostId = 'tr:' + ((rid && rid.textContent) || row.rowIndex || '');
      } else {
        const item = el.closest('article, li');
        if (item) hostId = 'item:' + ((item.getAttribute('data-testid') || item.textContent || '').trim().slice(0, 28));
      }
    }
    const aria = (el.getAttribute('aria-label') || '').slice(0, 60);
    // A toggle's own label flips with its state ("选择" -> "完成"). Keying it by
    // text made the crawler click it a second time and put the page back the way
    // it was, so the rows the toggle reveals were never reached. For a control
    // that reports its state, the test id alone identifies it.
    const stateful = el.getAttribute('aria-pressed') !== null || el.getAttribute('aria-expanded') !== null;
    const key = el.tagName + '|' + testid + '|' + aria + '|' + (stateful ? '' : text) + '|' + hostId;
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

// Same candidate list as STEP, without clicking: used to measure what was
// covered and what is still unseen when a page finishes.
const CANDIDATES = `(() => {
  const skip = ${SKIP.toString()};
  const sel = 'button, [role="tab"], [role="switch"], summary, select, a[href^="#"], input[type="checkbox"], [data-testid^="connection-more-"], [data-testid$="-toggle"]';
  const routes = ['#overview','#providers','#plugins','#modelGroups','#keys','#activity'];
  const out = [];
  for (const el of document.querySelectorAll(sel)) {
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
    let hostId = host && host !== el ? (host.getAttribute('data-testid') || '') : '';
    if (!hostId) {
      const row = el.closest('tr');
      if (row) {
        const rid = row.querySelector('code.request-id');
        hostId = 'tr:' + ((rid && rid.textContent) || 0);
      } else {
        const item = el.closest('article, li');
        if (item) hostId = 'item:' + ((item.getAttribute('data-testid') || item.textContent || '').trim().slice(0, 28));
      }
    }
    const aria = (el.getAttribute('aria-label') || '').slice(0, 60);
    const stateful = el.getAttribute('aria-pressed') !== null || el.getAttribute('aria-expanded') !== null;
    out.push(el.tagName + '|' + testid + '|' + aria + '|' + (stateful ? '' : text) + '|' + hostId);
  }
  return out;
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
const clickLog = [];
// Whatever happens inside the loop, the per-page JSON lines and the screenshots
// already taken are still evidence: write the summary, then exit non-zero.
try {
for (const [pi, hash] of pages.entries()) {
  const url = `${base}/app/?t=v6${pi}#${hash}`;
  let reload = 0;
  const load = async () => {
    const url = `${base}/app/?t=v6${pi}&r=${reload++}#${hash}`;
    // A navigate that never returns means the page is still busy (a package
    // install in flight, a stuck paint). Unhandled, that one timeout killed the
    // whole run and threw away every page already covered, so stop the loading
    // and retry once; a page that still refuses is recorded and skipped.
    try {
      await send('Page.navigate', { url });
    } catch (error) {
      await send('Page.stopLoading').catch(() => {});
      await sleep(1000);
      try {
        await send('Page.navigate', { url: `${url}&retry=1` });
      } catch (second) {
        errors.push({ kind: 'navigate', text: String(second?.message ?? second).slice(0, 160) });
        console.log(`  (${hash}) navigate failed: ${second?.message ?? second}`);
        return;
      }
    }
    await sleep(700);
    // Wait for the control list to finish rendering, not merely to appear: a
    // drawer's data (55 installed packages, 239 discover entries) can still be
    // painting when the first few buttons are already there. Reading a partial
    // list made a page look finished at 45 clicks instead of ~290 — the run then
    // "passed" with `remainingUnseen: 0` because it had only ever seen the part
    // that happened to be painted. Stable means three consecutive samples with
    // the same non-trivial count.
    let last = -1, stable = 0;
    for (let t = 0; t < 120; t++) {
      const count = await evaluate(COUNT).catch(() => 0);
      if (count > 3 && count === last) stable++; else stable = 0;
      last = count;
      if (stable >= 5) break;
      await sleep(250);
    }
    // The control count reaches its final value before the list finishes
    // painting its last rows, so give the page one more beat.
    await sleep(1200);
  };
  await load();
  const seen = new Set();
  const before = errors.length;
  let clicked = 0, overlays = 0, reloads = 0;
  const pageDir = hash;
  mkdirSync(join(out, pageDir), { recursive: true });
  const initialKeys = new Set(await evaluate(CANDIDATES));
  const t0 = Date.now();
  const budget = Number(process.env.BUDGET_MS ?? 240000);
  for (let step = 0; step < 1500; step++) {
    if (Date.now() - t0 > budget) { console.log(`  (${hash}) time budget reached after ${clicked} clicks`); break; }
    let res;
    try { res = await evaluate(STEP([...seen])); }
    catch (error) {
      errors.push({ kind: 'cdp', text: (String(error?.message ?? error)).slice(0, 160) });
      console.log(`  (${hash}) cdp error at ${clicked} clicks: ${error?.message ?? error}`);
      await load();
      continue;
    }
    if (!res || res.left === 0) {
      // A filter/tab may have emptied the list: reload restores it. A single
      // reload is not enough evidence — a slow paint once made a page look
      // finished at 39 of ~290 controls — so two independent fresh loads must
      // both come back with nothing new before the page counts as done.
      let emptyRuns = 0;
      for (let attempt = 0; attempt < 2 && emptyRuns < 2; attempt++) {
        reloads++;
        await load();
        res = await evaluate(STEP([...seen]));
        if (!res || res.left === 0) emptyRuns++;
        else break;
      }
      if (!res || res.left === 0) {
        if (process.env.UI_CRAWL_DEBUG === '1') {
          const state = await evaluate(`(() => ({
            tab: [...document.querySelectorAll('[data-testid$="-tab-installed"], [data-testid$="-tab-discover"], [data-testid$="-tab-agents"]')].find(b => (b.getAttribute('aria-selected') ?? b.getAttribute('aria-pressed')) === 'true')?.getAttribute('data-testid') ?? null,
            candidates: document.querySelectorAll('button, [role="tab"], a[href^="#"], [role="switch"]').length,
            installedCards: document.querySelectorAll('[data-testid^="plugin-open-"]').length,
            hash: location.hash,
          }))()`);
          console.log(`  (${hash}) stop: seen=${seen.size} ${JSON.stringify(state)}`);
        }
        break;
      }
    }
    seen.add(res.key);
    clicked++;
    if (clicked % 25 === 0) console.log(`  (${hash}) clicked=${clicked}...`);
    await sleep(380);
    const state = await evaluate(`(() => ({
      hash: location.hash,
      dialog: !!document.querySelector('dialog[open]'),
      drawer: !!document.querySelector('[data-testid="add-connection-drawer"], .drawer, [data-testid$="-drawer"]'),
      menu: !!document.querySelector('[role="menu"], [data-testid$="-menu"]'),
    }))()`);
    const isOverlay = Boolean(state.dialog || state.drawer || state.menu);
    // One screenshot per click, named by its sequence and the control it hit:
    // every element has a picture to inspect, not only the ones that opened a panel.
    const label = (res.testid || res.tag || 'el').replace(/[^a-z0-9_-]/gi, '_').slice(0, 28);
    const shotFile = join(pageDir, String(clicked).padStart(3, '0') + '-' + label);
    await shoot(shotFile);
    clickLog.push({ page: hash, step: clicked, tag: res.tag, testid: res.testid, text: res.text, overlay: isOverlay, shot: shotFile + '.jpg' });
    if (isOverlay) {
      overlays++;
      await evaluate(`(() => {
        const close = document.querySelector('[data-testid="drawer-close"], [data-testid="confirm-cancel"], [data-testid="prompt-cancel"], button[aria-label="Close"], button[aria-label="关闭"]');
        if (close) close.click();
        return true;
      })()`);
      await sleep(150);
      for (const type of ['keyDown', 'keyUp']) await send('Input.dispatchKeyEvent', { type, key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 });
      await sleep(150);
      // A drawer without a drawer-close button (connection-detail) or a modal
      // whose close icon sits inside the dialog needs a second pass; without it
      // the backdrop stays up and every later click hits the overlay.
      const stuck = await evaluate(`Boolean(document.querySelector('.drawer, dialog[open], .modal[open], [role="menu"]'))`).catch(() => false);
      if (stuck) {
        await evaluate(`(() => {
          for (const dialog of document.querySelectorAll('dialog[open]')) {
            const btn = dialog.querySelector('button[aria-label="关闭"], button[aria-label="Close"], [data-testid="drawer-close"]');
            if (btn) btn.click();
          }
          return true;
        })()`).catch(() => {});
        await sleep(120);
        for (const type of ['keyDown', 'keyUp']) await send('Input.dispatchKeyEvent', { type, key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 }).catch(() => {});
        await sleep(150);
      }
    }
    // list collapsed (filter/tab) or navigated away: reload to restore the full list
    const left = await evaluate(COUNT);
    if (state.hash !== `#${hash}` || left < 4) {
      reloads++;
      await load();
    }
  }
  const endKeys = await evaluate(CANDIDATES).catch(() => []);
  const remaining = endKeys.filter(k => !seen.has(k));
  const row = {
    page: hash,
    controlsAtLoad: initialKeys.size,
    clicked,
    remainingUnseen: remaining.length,
    overlays,
    reloads,
    errors: errors.slice(before).slice(0, 5),
    secs: Math.round((Date.now() - t0) / 1000),
  };
  summary.push(row);
  console.log(JSON.stringify(row));
}
} catch (fatal) {
  errors.push({ kind: 'fatal', text: String(fatal?.stack ?? fatal).slice(0, 400) });
  console.log(`crawl stopped: ${fatal?.message ?? fatal}`);
}
writeFileSync(join(out, 'summary.json'), JSON.stringify({ summary, errors }, null, 2));
writeFileSync(join(out, 'clicks.jsonl'), clickLog.map(entry => JSON.stringify(entry)).join('\n') + '\n');
const fatal = errors.some(entry => entry.kind === 'fatal' || entry.kind === 'navigate');
const incomplete = summary.length !== pages.length || summary.some(row => row.remainingUnseen > 0) || errors.length > 0;
child.kill();
process.exit(incomplete || fatal ? 1 : 0);
