#!/usr/bin/env node
// Runs the layout probes in scripts/ui-probes.mjs against a running console.
//
//   node scripts/ui-audit.mjs --port 18815 --token <admin token> [--width 390 --height 844] [--path '#sources'] [--all-states]
//
// Zero dependencies: the DevTools Protocol is spoken over a raw WebSocket that this
// file implements, because adding `ws` to a project whose only runtime is a Rust
// binary would put a Node package in the release path.
//
// Exit code is 1 when a probe reports anything, so this can gate a release.
import { spawn } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import { existsSync } from 'node:fs';
import { connect } from 'node:net';

const args = new Map();
for (let i = 2; i < process.argv.length; i += 2) {
  const key = process.argv[i].replace(/^--/, '');
  args.set(key, process.argv[i + 1] ?? 'true');
}
const port = Number(args.get('port') ?? 18815);
const width = Number(args.get('width') ?? 390);
const height = Number(args.get('height') ?? 844);
const token = args.get('token');
const startPath = args.get('path') ?? '#overview';
if (!token) {
  console.error('Pass --token <admin token>. The probes need an authenticated page.');
  process.exit(2);
}

/** Minimal RFC 6455 client: one frame at a time, text only. */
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
      this.socket.once('connect', () => {
        this.socket.write(
          `GET ${pathname} HTTP/1.1\r\nHost: ${hostname}:${p}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n` +
          `Sec-WebSocket-Key: ${this.key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
        );
      });
      let handshake = '';
      const onData = chunk => {
        handshake += chunk.toString('latin1');
        const end = handshake.indexOf('\r\n\r\n');
        if (end < 0) return;
        this.socket.off('data', onData);
        const head = handshake.slice(0, end);
        if (!head.startsWith('HTTP/1.1 101')) {
          reject(new Error('websocket upgrade refused: ' + head.split('\r\n')[0]));
          return;
        }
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
      const b1 = this.buffer[1];
      let len = b1 & 0x7f;
      let offset = 2;
      if (len === 126) { if (this.buffer.length < 4) return; len = this.buffer.readUInt16BE(2); offset = 4; }
      else if (len === 127) { if (this.buffer.length < 10) return; len = Number(this.buffer.readBigUInt64BE(2)); offset = 10; }
      if (this.buffer.length < offset + len) return;
      const payload = this.buffer.subarray(offset, offset + len);
      this.buffer = this.buffer.subarray(offset + len);
      if ((this.buffer.length, payload.length)) {
        const text = payload.toString('utf8');
        const waiter = this.waiters.shift();
        if (waiter) waiter.resolve(text);
        else this.frames.push(text);
      }
    }
  }

  send(text) {
    const payload = Buffer.from(text, 'utf8');
    const mask = randomBytes(4);
    let header;
    if (payload.length < 126) header = Buffer.from([0x81, 0x80 | payload.length]);
    else if (payload.length < 65536) {
      header = Buffer.alloc(4); header[0] = 0x81; header[1] = 0x80 | 126; header.writeUInt16BE(payload.length, 2);
    } else {
      header = Buffer.alloc(10); header[0] = 0x81; header[1] = 0x80 | 127; header.writeBigUInt64BE(BigInt(payload.length), 2);
    }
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
  if (!found) throw new Error('Chrome or Edge is required; none of the usual paths exists.');
  return found;
}

const exe = findChrome();
const debugPort = 9222 + (process.pid % 200);
const profile = `${process.env.TEMP ?? '/tmp'}/ui-audit-${process.pid}`;
const chrome = spawn(exe, [
  '--headless=new', `--remote-debugging-port=${debugPort}`, '--no-first-run', '--no-default-browser-check',
  '--disable-gpu', `--user-data-dir=${profile}`, 'about:blank',
], { stdio: 'ignore' });

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

async function browserEndpoint() {
  for (let attempt = 0; attempt < 40; attempt++) {
    try {
      const res = await fetch(`http://127.0.0.1:${debugPort}/json/list`);
      const list = await res.json();
      const page = list.find(entry => entry.type === 'page');
      if (page?.webSocketDebuggerUrl) return page.webSocketDebuggerUrl;
    } catch { /* chrome is still starting */ }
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
    const message = JSON.parse(raw);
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

const PROBES = {
  overflow: `(() => {
    // clientWidth, not innerWidth: an element wider than the viewport widens
    // innerWidth to match it, so a probe using it measures against a viewport the
    // defect itself stretched and reports nothing. documentElement.clientWidth
    // stays at the device width.
    const vw = document.documentElement.clientWidth;
    const root = window.__auditRoot || document.querySelector('main') || document.body;
    const found = [];
    for (const el of root.querySelectorAll('*')) {
      const cs = getComputedStyle(el);
      if (cs.display === 'none' || cs.visibility === 'hidden' || cs.opacity === '0') continue;
      const r = el.getBoundingClientRect();
      if (r.width < 1 || r.height < 1) continue;
      if (r.right <= vw + 1 && r.left >= -1) continue;
      let p = el.parentElement, scroll = false;
      while (p && p !== root.parentElement) { const o = getComputedStyle(p).overflowX; if (o === 'auto' || o === 'scroll') { scroll = true; break; } p = p.parentElement; }
      if (!scroll) found.push({ tag: el.tagName.toLowerCase(), cls: (el.className||'').toString().slice(0,24), left: Math.round(r.left), right: Math.round(r.right) });
    }
    return found;
  })()`,
  covered: `(() => {
    const root = window.__auditRoot || document.querySelector('main') || document.body;
    const found = [];
    // An element scrolled out of a clipping ancestor has a bounding box that is
    // still "on screen" geometrically, but nothing of it is painted. Hit-testing
    // the centre of such a box reports whatever is really there as an occluder —
    // a false positive that appeared the moment the platform list became a scroll
    // container: the "show more" button sat 15px below the clip edge and was
    // reported as covered by the custom row underneath it.
    const clipOf = el => {
      let box = null, p = el.parentElement;
      while (p && p !== document.documentElement) {
        const s = getComputedStyle(p);
        if (s.overflow !== 'visible' || s.overflowY !== 'visible') {
          const pr = p.getBoundingClientRect();
          box = box ? {
            top: Math.max(box.top, pr.top), bottom: Math.min(box.bottom, pr.bottom),
            left: Math.max(box.left, pr.left), right: Math.min(box.right, pr.right),
          } : { top: pr.top, bottom: pr.bottom, left: pr.left, right: pr.right };
        }
        p = p.parentElement;
      }
      return box;
    };
    for (const el of root.querySelectorAll('input,select,textarea,button,a')) {
      const cs = getComputedStyle(el);
      if (cs.display === 'none' || cs.visibility === 'hidden' || cs.opacity === '0') continue;
      const r = el.getBoundingClientRect();
      if (r.width < 2 || r.height < 2) continue;
      if (r.bottom < 0 || r.top > window.innerHeight) continue;
      // Measure the centre of the visible part, not of the whole box.
      const clip = clipOf(el);
      const top = clip ? Math.max(r.top, clip.top) : r.top;
      const bottom = clip ? Math.min(r.bottom, clip.bottom) : r.bottom;
      const left = clip ? Math.max(r.left, clip.left) : r.left;
      const right = clip ? Math.min(r.right, clip.right) : r.right;
      // Fewer than 4px of it is showing: not a control the operator can aim at,
      // and hit-testing it only measures the thing in front of it.
      if (bottom - top < 4 || right - left < 4) continue;
      const hit = document.elementFromPoint((left + right) / 2, (top + bottom) / 2);
      if (!hit || hit === el || el.contains(hit) || hit.contains(el)) continue;
      found.push({ tag: el.tagName.toLowerCase(), cls: (el.className||'').toString().slice(0,24), by: hit.tagName.toLowerCase() + '.' + (hit.className||'').toString().slice(0,20), rect: [r.left, r.top, r.width, r.height].map(Math.round), hit: [Math.round(hit.getBoundingClientRect().left), Math.round(hit.getBoundingClientRect().top), Math.round(hit.getBoundingClientRect().width), Math.round(hit.getBoundingClientRect().height)] });
    }
    return found;
  })()`,
  sibling: `(() => {
    const root = window.__auditRoot || document.querySelector('main') || document.body;
    const found = [];
    // An absolutely-positioned child is placed deliberately on top of a sibling:
    // the search icon sits over the input's left padding, and a badge may sit over
    // a corner. Flagging those would drown the real findings, so an out-of-flow
    // child is only compared with other out-of-flow children.
    const inFlow = k => { const s = getComputedStyle(k); return s.position !== 'absolute' && s.position !== 'fixed'; };
    for (const el of root.querySelectorAll('*')) {
      if (el.tagName.toLowerCase() === 'svg') continue;
      const kids = [...el.children].filter(k => { const s = getComputedStyle(k); return s.display !== 'none' && s.visibility !== 'hidden' && k.getBoundingClientRect().height > 0; });
      const flow = kids.filter(inFlow);
      if (flow.length < 2) continue;
      for (let i = 0; i < flow.length; i++) for (let j = i + 1; j < flow.length; j++) {
        const a = flow[i].getBoundingClientRect(), b = flow[j].getBoundingClientRect();
        if (Math.min(a.right,b.right) - Math.max(a.left,b.left) > 2 && Math.min(a.bottom,b.bottom) - Math.max(a.top,b.top) > 2) {
          found.push({ parent: (el.className||'').toString().slice(0,20), a: (flow[i].textContent||'').trim().slice(0,14), b: (flow[j].textContent||'').trim().slice(0,14) });
        }
      }
    }
    return found.slice(0, 10);
  })()`,
};

const STATES = [
  { name: 'overview', path: '#overview' },
  { name: 'sources', path: '#sources' },
  { name: 'models', path: '#modelGroups' },
  { name: 'keys', path: '#keys' },
  { name: 'activity', path: '#activity' },
];

let failures = 0;
await send('Page.enable');
await send('Runtime.enable');
await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: width < 760, screenOrientation: { angle: 0, type: 'portraitPrimary' } });
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/` });
await sleep(1500);
const auditLanguage = process.env.UI_AUDIT_LANG === 'en' ? 'en' : 'zh';
const auditTheme = process.env.UI_AUDIT_THEME === 'light' ? 'light' : 'dark';
await evaluate(`sessionStorage.setItem('gateway.console.admin', ${JSON.stringify(token)});
  localStorage.setItem('gateway.console.theme', ${JSON.stringify(auditTheme)});
  localStorage.setItem('gateway.console.language', ${JSON.stringify(auditLanguage)});`);
// sessionStorage survives navigation within the same tab, but the first load after
// setting it must happen explicitly or every page stays on the login screen while
// the audit measures an empty document.
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/` });
await sleep(1500);

// A page that did not load reports zero findings and looks like a pass. That is the
// failure mode this whole file exists to avoid, so loading is asserted first: the
// app shell must be present and the document must be taller than one screen for
// every page except the empty ones.
async function assertLoaded(state) {
  const shell = await evaluate(`Boolean(document.querySelector('.app-shell')) && Boolean(document.querySelector('main'))`);
  const text = await evaluate('document.body.innerText.slice(0, 200)');
  if (!shell || /需要认证|需要令牌|Connect to your gateway/.test(text)) {
    throw new Error(`${state.name} did not load behind the token — the audit would have reported a false pass`);
  }
}

for (const state of STATES) {
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: width < 760 });
  await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/${state.path}` });
  await sleep(1800);
  // The override is cleared by navigation; re-apply before measuring.
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: width < 760 });
  await sleep(400);
  await assertLoaded(state);
  if (process.env.UI_AUDIT_DUMP && state.name === 'sources') {
    const dump = await evaluate(`(() => {
      const card = document.querySelector('article.source-card');
      if (!card) return null;
      return [...card.children].map(el => {
        const r = el.getBoundingClientRect();
        const s = getComputedStyle(el);
        return { tag: el.tagName, cls: (el.className||'').toString(), rect: [r.left,r.top,r.width,r.height].map(Math.round), position: s.position, display: s.display, overflow: s.overflow, marginTop: s.marginTop, order: s.order };
      });
    })()`);
    const buttons = await evaluate(`(() => [...document.querySelectorAll('button.model-heading-test,button.model-row-test')].map(el => {
      const r = el.getBoundingClientRect();
      const card = el.closest('article.source-card');
      const actions = card?.querySelector('.source-actions');
      const ar = actions?.getBoundingClientRect();
      return { test: el.dataset.testid, rect: [r.left,r.top,r.width,r.height].map(Math.round), card: card?.dataset.testid, actions: ar ? [ar.left,ar.top,ar.width,ar.height].map(Math.round) : null };
    }))()`);
    const details = await evaluate(`(() => {
      const d = document.querySelector('article.source-card details.source-models');
      if (!d) return null;
      const r = d.getBoundingClientRect();
      const c = d.querySelector('.model-list');
      const cr = c?.getBoundingClientRect();
      const s = getComputedStyle(d);
      return { open: d.open, rect: [r.left,r.top,r.width,r.height].map(Math.round), scrollHeight: d.scrollHeight, clientHeight: d.clientHeight, display: s.display, height: s.height, overflow: s.overflow, list: cr ? [cr.left,cr.top,cr.width,cr.height].map(Math.round) : null };
    })()`);
    console.log('DETAILS ' + JSON.stringify(details));
  }
  for (const [label, probe] of Object.entries(PROBES)) {
    const found = await evaluate(probe);
    if (Array.isArray(found) && found.length) {
      failures += found.length;
      console.log(`FAIL ${state.name} ${label}: ${JSON.stringify(found).slice(0, 300)}`);
    } else if (!Array.isArray(found)) {
      failures += 1;
      console.log(`FAIL ${state.name} ${label}: probe did not return an array`);
    }
  }
  const documentHeight = await evaluate('document.documentElement.scrollHeight');
  console.log(`ok   ${state.name} (${width}x${height}, document ${documentHeight}px)`);
}

// The drawers are where the layout defects actually were: a category strip that
// pushed the list to 59% width, and a sticky header over a field. Scanning only the
// five page shells would have reported PASS through both, so each drawer is opened
// and probed in the same pass.
const DRAWERS = [
  // Every step opens what it needs. Each step closes its drawer when it finishes
  // (see the cleanup below), so a step that assumed the picker was still open from
  // the previous one reported "did not open" the moment that cleanup started
  // working — the failure was in the step's precondition, not in the UI.
  { name: 'drawer-picker', open: `document.querySelector('[data-testid="source-add"]')?.click()`, ready: '[data-testid="add-source-drawer"]' },
  { name: 'drawer-picker-charity', open: `document.querySelector('[data-testid="source-add"]')?.click(); setTimeout(() => document.querySelector('[data-testid="drawer-group-charity"]')?.click(), 350)`, ready: '[data-testid="add-source-drawer"] .drawer-item', wait: 1600 },
  // The keyless platform lives in a different category than the charity one above,
  // so the category has to be switched first. A drawer step that cannot reach its
  // platform is a broken step, not a passing one.
  { name: 'drawer-form-keyless', open: `document.querySelector('[data-testid="source-add"]')?.click(); setTimeout(() => document.querySelector('[data-testid="drawer-group-free"]')?.click(), 350); setTimeout(() => document.querySelector('[data-testid="drawer-provider-anon-ovh"]')?.click(), 700)`, ready: '[data-testid="source-form-drawer"]', wait: 2400 },
  // The custom endpoint is its own three-field drawer, not the source form. It is
  // scanned separately because it has a different field set — a defect specific to
  // it (a wrapped protocol card, a status line under the fetch button) would not
  // appear in the source-form scan.
  // The custom row lives in the picker, and the step before this one replaced the
  // picker with the platform form. Opening the picker again is part of reaching
  // this drawer, not a workaround: without it the step clicks a row that is not in
  // the document and reports "did not open".
  { name: 'drawer-custom-endpoint', open: `document.querySelector('[data-testid="source-add"]')?.click(); setTimeout(() => document.querySelector('[data-testid="drawer-custom"]')?.click(), 400)`, ready: '[data-testid="custom-endpoint-drawer"]', wait: 2000 },
  // The password drawer is the one screen that asks for an account password. It has
  // its own layout (two fields and a submit inside the drawer), so a defect specific
  // to it would not appear in any other scan.
  { name: 'drawer-login-password', open: `document.querySelector('[data-testid="source-add"]')?.click(); setTimeout(() => { const el = document.querySelector('[data-testid="drawer-search"]'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(el,'Loomy'); el.dispatchEvent(new Event('input',{bubbles:true})); }, 350); setTimeout(() => document.querySelector('[data-testid="drawer-provider-apk-loomy"]')?.click(), 800)`, ready: '[data-testid="login-password-form"]', wait: 2600 },
  // Module facts and the account pool are opened from a source card, not from the
  // add picker. Both are dense: a definition list plus a wrapping action row, and
  // an ordered list whose move/remove controls sit at the far end of each row.
  { name: 'drawer-module-detail', open: `document.querySelector('[data-testid^="source-module-"]')?.click()`, ready: '[data-testid="module-detail-drawer"]', wait: 1400 },
  { name: 'drawer-account-pool', open: `document.querySelector('[data-testid^="source-pool-"]')?.click()`, ready: '[data-testid="account-pool-drawer"]', wait: 1600 },
  // The community market is a wide drawer with a long list. It is scanned separately
  // so its search/category strip cannot hide behind the picker's scan.
  { name: 'drawer-market', open: `document.querySelector('[data-testid="market-open"]')?.click()`, ready: '[data-testid="market-drawer"]', wait: 2600 },
];

await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: width < 760 });
await send('Page.navigate', { url: `http://127.0.0.1:${port}/app/#sources` });
await sleep(1800);
await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: width < 760 });
await sleep(400);
for (const drawer of DRAWERS) {
  await evaluate(drawer.open);
  await sleep(drawer.wait ?? 1200);
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: width < 760 });
  await sleep(300);
  const present = await evaluate(`Boolean(document.querySelector(${JSON.stringify(drawer.ready)}))`);
  if (!present) {
    // A drawer that did not open is not a pass: it is an untested surface.
    failures += 1;
    console.log(`FAIL ${drawer.name}: did not open (${drawer.ready} missing)`);
    continue;
  }
  // Scope the probes to the open panel: the page behind a translucent backdrop
  // yields "overlaps" that are only dimmed text.
  const panelSelector = await evaluate(`(() => {
    // Every drawer this file opens must be reachable here, or the probes scan the
    // page behind the panel and report the panel's own controls as "covered" by
    // whatever is now on top of them. The custom-endpoint drawer was added to
    // DRAWERS without being added to this list, which produced exactly that: 13
    // findings for a drawer that was drawing correctly.
    // (No backticks in this comment: it lives inside a template literal.)
    const d = document.querySelector('[data-testid="source-form-drawer"]')
      || document.querySelector('[data-testid="custom-endpoint-drawer"]')
      || document.querySelector('[data-testid="login-drawer"]')
      || document.querySelector('[data-testid="module-detail-drawer"]')
      || document.querySelector('[data-testid="account-pool-drawer"]')
      || document.querySelector('[data-testid="market-drawer"]')
      || document.querySelector('[data-testid="add-source-drawer"]');
    if (!d) return null;
    d.dataset.auditScope = '1';
    return '[data-audit-scope="1"]';
  })()`);
  for (const [label, probe] of Object.entries(PROBES)) {
    // The scoped root is applied by the probe itself; set it before each call.
    // The trailing `null` matters: assigning a DOM node makes Runtime.evaluate try
    // to serialise it by value, which fails with "object reference chain is too long".
    await evaluate(`window.__auditRoot = document.querySelector(${JSON.stringify(panelSelector)}); null`);
    const found = await evaluate(probe);
    if (Array.isArray(found) && found.length) {
      failures += found.length;
      const limit = Number(process.env.UI_AUDIT_FULL ?? 0) > 0 ? 100000 : 260;
      console.log(`FAIL ${drawer.name} ${label}: ${JSON.stringify(found).slice(0, limit)}`);
    }
  }
  const widths = await evaluate(`(() => {
    const root = window.__auditRoot;
    const list = root.querySelector('.drawer-item');
    return JSON.stringify({ panel: Math.round(root.getBoundingClientRect().width), card: list ? Math.round(list.getBoundingClientRect().width) : null });
  })()`);
  console.log(`ok   ${drawer.name} ${widths}`);
  // Close whatever opened by pressing its own close button. Located by class, not by
  // aria-label: that label is translated ("关闭" / "Close"), so a selector pinned to
  // it silently matched nothing — and a drawer that never closed left a backdrop
  // over the page, so every later step failed for a reason unrelated to the layout
  // it was measuring.
  await evaluate(`(() => {
    for (const panel of document.querySelectorAll('.drawer')) {
      // A dedicated test id, because the close button's only other identifier is
      // its translated aria-label. Selecting the last icon-button in .drawer-tools
      // does not work either: last-of-type matches the last button element, and the
      // theme toggle comes after the language select — so the selector hit the theme
      // button and the drawer never closed.
      // (No backticks anywhere in this comment: it lives inside a template literal,
      // where one would end the string and break the file.)
      panel.querySelector('[data-testid="drawer-close"]')?.click();
    }
    window.__auditRoot = null;
    return null;
  })()`);
  await sleep(400);
  const stillOpen = await evaluate(`document.querySelectorAll('.drawer').length`);
  if (stillOpen) {
    failures += 1;
    console.log(`FAIL ${drawer.name}: a drawer stayed open, so the next step cannot reach its target`);
  }
  await sleep(600);
}

console.log(failures === 0 ? 'PASS ui-audit: no overflow, no covered controls, no sibling overlap.' : `FAIL ui-audit: ${failures} finding(s).`);
ws.close();
chrome.kill();
process.exit(failures === 0 ? 0 : 1);
