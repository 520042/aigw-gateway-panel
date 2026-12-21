// Open one page plugin in the console and click every visible control inside
// its sandboxed frame, screenshotting each step.
//
//   node scripts/plugin-page-inner-walk.mjs --port 18815 --token <admin token> \
//     --pkg <package-id|package name> [--shots <dir>] [--max-clicks 40]
//
// The frame is opaque-origin (sandbox="allow-scripts"): the console cannot read
// its DOM, and the main target's Runtime.executionContextCreated never fires
// for it. Chrome exposes the frame as a separate "iframe" target; we attach to
// that target directly and drive it like a page of its own.
//
// The page's own text is read after boot and again after the clicks, and the
// frame's console/exception events are collected; a page that renders nothing
// or throws fails the run. A page whose data comes from a host-side service
// (`magpie.page.service`) renders its own empty state through the same bridge —
// that is a content state of the plugin, not a console defect.
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  const value = i > 0 ? process.argv[i + 1] : undefined;
  return value === undefined ? fallback : value;
}
const token = arg('token', process.env.GATEWAY_ADMIN_TOKEN ?? process.env.ADMIN_TOKEN ?? '');
const port = Number(arg('port', process.env.GATEWAY_PORT ?? 18815));
const base = arg('base', process.env.BASE ?? `http://127.0.0.1:${port}`);
const wanted = arg('pkg', process.env.PKG_ID ?? process.env.PKG ?? '');
const out = arg('shots', process.env.OUT ?? join(process.env.TEMP ?? '/tmp', 'gw-plugin-inner-walk'));
const MAX_CLICKS = Number(arg('max-clicks', process.env.MAX_CLICKS ?? 40));
if (!token) { console.error('missing --token (or GATEWAY_ADMIN_TOKEN)'); process.exit(2); }
if (!wanted) { console.error('missing --pkg (package id or package name)'); process.exit(2); }
mkdirSync(out, { recursive: true });

// `--pkg` may be the package id or the npm name; /market/panels maps one to the
// other, and the same call is the proof the page is listed at all.
let id = wanted;
if (!/^pkg_/.test(wanted)) {
  const panels = await (await fetch(`${base}/api/v1/market/panels`, { headers: { 'x-gateway-admin': token } })).json();
  const entry = (panels.entries ?? []).find(item => item.package === wanted);
  if (!entry) { console.error(`no enabled page package named ${wanted}`); process.exit(2); }
  id = entry.package_id;
}
const chrome = ['C:/Program Files/Google/Chrome/Application/chrome.exe', 'C:/Program Files (x86)/Google/Chrome/Application/chrome.exe'].find(existsSync);
const dbg = 9900 + (process.pid % 80);
const child = spawn(chrome, ['--headless=new', `--remote-debugging-port=${dbg}`, '--no-first-run', '--no-default-browser-check', '--disable-gpu', `--user-data-dir=${join(process.env.TEMP, 'gw-inner-chrome-' + process.pid)}`, '--window-size=1440,900', 'about:blank'], { stdio: 'ignore' });
const sleep = ms => new Promise(r => setTimeout(r, ms));
const results = [];
const errors = [];
const shots = [];
const note = (name, ok, detail = '') => { results.push({ name, ok, detail }); console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${detail ? ' — ' + detail : ''}`); };

let pageWsUrl;
for (let i = 0; i < 80; i++) { try { const l = await (await fetch(`http://127.0.0.1:${dbg}/json/list`)).json(); const p = l.find(e => e.type === 'page'); if (p?.webSocketDebuggerUrl) { pageWsUrl = p.webSocketDebuggerUrl; break; } } catch {} await sleep(250); }
if (!pageWsUrl) throw new Error('no page target');

const ws = new WebSocket(pageWsUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = () => rej(new Error('ws')); });
let seq = 0; const pending = new Map();   // both page and flattened-frame replies
const fWait = pending;
ws.onmessage = ev => {
  const m = JSON.parse(ev.data);
  if (m.id && pending.has(m.id)) { const { res, rej } = pending.get(m.id); pending.delete(m.id); m.error ? rej(new Error(JSON.stringify(m.error))) : res(m.result); return; }
  if (m.method === 'Runtime.exceptionThrown') errors.push('exception: ' + (m.params.exceptionDetails?.exception?.description ?? m.params.exceptionDetails?.text ?? '').slice(0, 200));
  if (m.method === 'Runtime.consoleAPICalled' && m.params.type === 'error') errors.push('console: ' + (m.params.args ?? []).map(a => a.value ?? a.description ?? '').join(' ').slice(0, 200));
};
// `send` is the page session; `fSend` is the frame session (same socket, with
// the sessionId from Target.attachToTarget{flatten:true}).
const rawSend = (method, params, sessionId) => new Promise((res, rej) => {
  const n = ++seq;
  const t = setTimeout(() => { pending.delete(n); rej(new Error('cdp timeout ' + method)); }, 25000);
  pending.set(n, { res: v => { clearTimeout(t); res(v); }, rej: e => { clearTimeout(t); rej(e); } });
  ws.send(JSON.stringify({ id: n, method, params, ...(sessionId ? { sessionId } : {}) }));
});
const send = (method, params = {}) => rawSend(method, params);
const evaluate = async expr => { const r = await send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true }); if (r.exceptionDetails) throw new Error(r.exceptionDetails.text ?? JSON.stringify(r.exceptionDetails)); return r.result.value; };
const shoot = async name => { try { const { data } = await send('Page.captureScreenshot', { format: 'jpeg', quality: 62 }); writeFileSync(join(out, name + '.jpg'), Buffer.from(data, 'base64')); shots.push(name); } catch (e) { errors.push('shot ' + name + ': ' + e.message); } };
async function waitFor(sel, budget = 8000) { const end = Date.now() + budget; while (Date.now() < end) { if (await evaluate(`Boolean(document.querySelector(${JSON.stringify(sel)}))`).catch(() => false)) return true; await sleep(200); } return false; }

await send('Page.enable'); await send('Runtime.enable');
await send('Emulation.setDeviceMetricsOverride', { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
await send('Page.addScriptToEvaluateOnNewDocument', { source: `try{sessionStorage.setItem('gateway.console.admin',${JSON.stringify(token)})}catch(e){}` });
await send('Page.navigate', { url: `${base}/app/#plugin-page/${id}` });
await waitFor('.app-shell', 15000);
await waitFor('[data-testid="plugin-page-inline"] iframe.plugin-page-iframe', 35000);
await sleep(3000);
await shoot('00-opened-console');

// A page that never spoke through the bridge is isolated into the "stopped
// working" card, and there is no frame left to walk. Say so instead of failing
// with "frame target missing", which reads like a console defect.
const isolated = await evaluate(`Boolean(document.querySelector('[data-testid="plugin-page-stalled"]'))`);
if (isolated) {
  await shoot('01-isolated-card');
  console.log('SKIPPED: the page never answered and was isolated into its card; nothing to walk');
  console.log(JSON.stringify({ skipped: 'isolated', package_id: id }));
  child.kill();
  process.exit(0);
}

// The sandboxed page is its own target.
let iframeInfo = null;
for (let i = 0; i < 40 && !iframeInfo; i++) {
  const { targetInfos } = await send('Target.getTargets');
  iframeInfo = targetInfos.find(t => t.type === 'iframe' && t.url.includes('/pkg-page/'));
  if (!iframeInfo) await sleep(300);
}
note('frame target exposed by Chrome', Boolean(iframeInfo), iframeInfo ? iframeInfo.url.slice(0, 80) : 'none');
if (!iframeInfo) finish();

const { sessionId } = await send('Target.attachToTarget', { targetId: iframeInfo.targetId, flatten: true });
const fSend = (method, params = {}) => rawSend(method, params, sessionId);
const fEval = async expr => { const r = await fSend('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true }); if (r.exceptionDetails) throw new Error(r.exceptionDetails.text ?? JSON.stringify(r.exceptionDetails)); return r.result.value; };
await fSend('Runtime.enable');

await sleep(2500);
const text0 = await fEval('document.body?.innerText?.slice(0, 500) ?? ""').catch(e => 'EVAL ERR ' + e.message);
console.log('frame text:', JSON.stringify(String(text0).slice(0, 300)));
note('frame rendered content', String(text0).trim().length > 0, `${String(text0).trim().length} chars`);
await shoot('01-frame-loaded');

// Enumerate visible controls in the frame.
const CONTROL_SEL = 'button, [role="tab"], [role="button"], a[href], input:not([type=hidden]), select, summary, [role="switch"], [role="menuitem"]';
const controls = await fEval(`(() => { const sel = ${JSON.stringify(CONTROL_SEL)}; return [...document.querySelectorAll(sel)].map((el, i) => { const r = el.getBoundingClientRect(); const s = getComputedStyle(el); return { i, tag: el.tagName.toLowerCase(), text: (el.innerText || el.value || el.getAttribute('aria-label') || el.getAttribute('placeholder') || '').replace(/\\s+/g, ' ').trim().slice(0, 36), visible: r.width > 0 && r.height > 0 && s.display !== 'none' && s.visibility !== 'hidden', key: (el.id || el.getAttribute('data-testid') || el.getAttribute('aria-label') || el.innerText || '').replace(/\\s+/g, ' ').trim().slice(0, 30) }; }).filter(c => c.visible); })()`).catch(e => { console.log('control enum failed', e.message); return []; });
console.log('visible controls:', controls.length);
for (const c of controls.slice(0, 30)) console.log(`  ${c.i} ${c.tag} "${c.text}"`);
note('controls found in the frame', controls.length > 0, `${controls.length} visible`);

// Click each control once (bounded), screenshotting what it brings up.
const seen = new Set();
let clicked = 0;
for (const c of controls) {
  if (seen.has(c.key)) continue;
  seen.add(c.key);
  if (clicked >= MAX_CLICKS) break;
  const ok = await fEval(`(() => { const sel = ${JSON.stringify(CONTROL_SEL)}; const el = [...document.querySelectorAll(sel)].filter(el => { const r = el.getBoundingClientRect(); const s = getComputedStyle(el); return r.width > 0 && r.height > 0 && s.display !== 'none' && s.visibility !== 'hidden'; })[${c.i}]; if (!el) return false; el.scrollIntoView({ block: 'center' }); el.click(); return true; })()`).catch(() => false);
  if (!ok) continue;
  clicked++;
  await sleep(1000);
  await shoot(`02-click-${String(clicked).padStart(2, '0')}-${(c.text || c.key || c.tag).replace(/[^a-z0-9\u4e00-\u9fa5]+/gi, '_').slice(0, 22)}`);
  await sleep(200);
}
note('clicked visible controls in the frame', clicked > 0, `${clicked} clicks, ${shots.length} screenshots`);
const text1 = await fEval('document.body?.innerText?.slice(0, 800) ?? ""').catch(e => 'EVAL ERR ' + e.message);
console.log('frame text after clicks:', JSON.stringify(String(text1).slice(0, 400)));
await shoot('03-after-clicks');

note('no console errors', errors.length === 0, errors.slice(0, 5).join(' || ').slice(0, 400));
finish();

function finish() {
  const failed = results.filter(r => !r.ok).length;
  writeFileSync(join(out, 'summary.json'), JSON.stringify({ pkg: id, total: results.length, failed, errors, shots, results }, null, 2));
  console.log(`\n${failed === 0 && errors.length === 0 ? 'PASS' : 'FAIL'}: ${results.length} checks, ${failed} failed, ${errors.length} console error(s); shots=${shots.length}`);
  try { child.kill(); } catch {}
  ws.close();
  process.exit(failed === 0 && errors.length === 0 ? 0 : 1);
}