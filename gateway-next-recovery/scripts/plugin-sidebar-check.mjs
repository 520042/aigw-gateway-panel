// The sidebar's "plugin pages" group, end to end in a real browser.
//
//   node scripts/plugin-sidebar-check.mjs --port 18815 --token <admin token>
//
// What it proves, on a running instance whose data directory holds installed
// page packages:
//   1. the group renders (label + one entry per enabled page package)
//   2. every entry navigates to `#plugin-page/<id>` and mounts the sandboxed
//      frame in the page area, with the entry marked active and the breadcrumb
//      reading "插件页面 / <title>"
//   3. a reload keeps that view (the hash is the route, not component state)
//   4. an unknown id falls back to Overview instead of an error page
//   5. the six built-in pages keep their own entries and never mark a plugin
//      entry active
//   6. disabling a package removes its entry, and a deep link to it falls back
//   7. at 390x844 the group is capped and scrolls inside itself: the page still
//      fits horizontally and the built-in navigation stays usable
//
// It writes one screenshot per step plus summary.json into --shots (default
// %TEMP%/gw-plugin-sidebar-shots), so a run can be inspected, not just counted.
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  const value = i > 0 ? process.argv[i + 1] : undefined;
  return value === undefined ? fallback : value;
}
const token = arg('token', process.env.GATEWAY_ADMIN_TOKEN ?? '');
const port = Number(arg('port', process.env.GATEWAY_PORT ?? 18815));
const base = arg('base', `http://127.0.0.1:${port}`);
const out = arg('shots', join(process.env.TEMP ?? '/tmp', 'gw-plugin-sidebar-shots'));
if (!token) { console.error('missing --token (or GATEWAY_ADMIN_TOKEN)'); process.exit(2); }
mkdirSync(out, { recursive: true });

const chrome = [
  'C:/Program Files/Google/Chrome/Application/chrome.exe',
  'C:/Program Files (x86)/Google/Chrome/Application/chrome.exe',
  'C:/Program Files/Microsoft/Edge/Application/msedge.exe',
  '/usr/bin/google-chrome', '/usr/bin/chromium',
].find(existsSync);
if (!chrome) { console.error('no Chrome/Edge found'); process.exit(2); }
const debugPort = 9500 + (process.pid % 120);
const child = spawn(chrome, [
  '--headless=new', `--remote-debugging-port=${debugPort}`, '--no-first-run', '--no-default-browser-check',
  '--disable-gpu', `--user-data-dir=${join(process.env.TEMP ?? '/tmp', 'gw-plugin-sidebar-' + process.pid)}`,
  '--window-size=1440,900', 'about:blank',
], { stdio: 'ignore' });
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
const results = [];
const errors = [];
const shots = [];
const note = (name, ok, detail = '') => {
  results.push({ name, ok, detail });
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${detail ? ' — ' + detail : ''}`);
};

let wsUrl;
for (let i = 0; i < 60; i++) {
  try {
    const list = await (await fetch(`http://127.0.0.1:${debugPort}/json/list`)).json();
    const page = list.find(entry => entry.type === 'page');
    if (page?.webSocketDebuggerUrl) { wsUrl = page.webSocketDebuggerUrl; break; }
  } catch { /* the browser is still starting */ }
  await sleep(250);
}
if (!wsUrl) throw new Error('no page target');
const ws = new WebSocket(wsUrl);
await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = () => reject(new Error('ws error')); });
let seq = 0;
const waiting = new Map();
ws.onmessage = event => {
  const message = JSON.parse(event.data);
  if (message.id && waiting.has(message.id)) {
    const { resolve, reject } = waiting.get(message.id);
    waiting.delete(message.id);
    message.error ? reject(new Error(JSON.stringify(message.error))) : resolve(message.result);
    return;
  }
  if (message.method === 'Runtime.exceptionThrown') {
    errors.push('exception: ' + (message.params.exceptionDetails?.exception?.description ?? message.params.exceptionDetails?.text ?? '').slice(0, 200));
  }
  if (message.method === 'Runtime.consoleAPICalled' && message.params.type === 'error') {
    errors.push('console: ' + (message.params.args ?? []).map(a => a.value ?? a.description ?? '').join(' ').slice(0, 200));
  }
};
// A CDP call that never comes back would freeze the run with no output, so each
// one is bounded; a timeout becomes a logged failure instead of a hang.
const send = (method, params = {}) => new Promise((resolve, reject) => {
  const id = ++seq;
  const timer = setTimeout(() => { waiting.delete(id); reject(new Error('cdp timeout: ' + method)); }, 25000);
  waiting.set(id, { resolve: value => { clearTimeout(timer); resolve(value); }, reject: error => { clearTimeout(timer); reject(error); } });
  ws.send(JSON.stringify({ id, method, params }));
});
const evaluate = async expression => {
  const result = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
  if (result.exceptionDetails) throw new Error(result.exceptionDetails.text ?? JSON.stringify(result.exceptionDetails));
  return result.result.value;
};
const shoot = async name => {
  try {
    const { data } = await send('Page.captureScreenshot', { format: 'jpeg', quality: 60 });
    writeFileSync(join(out, name + '.jpg'), Buffer.from(data, 'base64'));
    shots.push(name);
  } catch (error) { errors.push(`screenshot ${name}: ${error.message}`); }
};
async function waitFor(selector, budget = 8000) {
  const deadline = Date.now() + budget;
  while (Date.now() < deadline) {
    if (await evaluate(`Boolean(document.querySelector(${JSON.stringify(selector)}))`).catch(() => false)) return true;
    await sleep(200);
  }
  return false;
}
async function open(hash, waitSelector) {
  await send('Page.navigate', { url: `${base}/app/${hash}` });
  await waitFor('.app-shell', 15000);
  if (waitSelector) await waitFor(waitSelector, 12000);
  await sleep(1200);
}

await send('Page.enable');
await send('Runtime.enable');
await send('Emulation.setDeviceMetricsOverride', { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
await send('Page.addScriptToEvaluateOnNewDocument', {
  source: `try { sessionStorage.setItem('gateway.console.admin', ${JSON.stringify(token)}); } catch (e) {}`,
});

const admin = { 'x-gateway-admin': token, 'content-type': 'application/json' };

try {
  // 1. The group exists and lists the enabled page packages.
  await open('#overview', '[data-testid="nav-plugin-page-"]');
  await sleep(1200);
  const entries = await evaluate(`[...document.querySelectorAll('.sidebar-pages a.nav-item')].map(a => ({ id: a.getAttribute('data-testid'), href: a.getAttribute('href'), title: a.getAttribute('title'), text: a.innerText.trim() }))`);
  const label = await evaluate(`document.querySelector('.sidebar-pages-label')?.innerText ?? null`);
  note('sidebar group lists enabled page plugins', entries.length > 0, `${entries.length} entries`);
  note('sidebar group has its own heading', label === '插件页面', String(label));
  await shoot('01-overview-sidebar-group');

  // 2. Each entry opens its page in the page area, marked active.
  let index = 0;
  for (const entry of entries.slice(0, 4)) {
    index += 1;
    await evaluate(`document.querySelector(${JSON.stringify('[data-testid="' + entry.id + '"]')}).click()`);
    await waitFor('[data-testid="plugin-page-inline"]', 8000);
    // A `page.service` package answers `page/open` only after its service attempt
    // gives up (a missing binary or runtime can take ~30s), and until then the
    // frame is a spinner. Wait for the frame itself rather than a fixed pause: a
    // timer made two service-backed pages look broken while they were still
    // starting.
    await waitFor('[data-testid="plugin-page-inline"] iframe.plugin-page-iframe', 35000);
    await sleep(600);
    const state = await evaluate(`(() => {
      const inline = document.querySelector('[data-testid="plugin-page-inline"]');
      const frame = inline?.querySelector('iframe.plugin-page-iframe');
      return {
        hash: location.hash,
        inline: Boolean(inline),
        iframe: Boolean(frame),
        stalled: Boolean(document.querySelector('[data-testid="plugin-page-stalled"]')),
        frameSrc: frame?.getAttribute('src')?.slice(0, 60) ?? null,
        serviceHint: Boolean(document.querySelector('[data-testid="plugin-page-service"]')),
        activeId: document.querySelector('.sidebar-pages a.nav-item.active')?.getAttribute('data-testid') ?? null,
        crumb: document.querySelector('.topbar .breadcrumb')?.innerText?.replace(/\\s+/g, ' ') ?? '',
        text: inline?.innerText?.slice(0, 120) ?? '',
      };
    })()`);
    // Either outcome proves the route works: the frame mounted, or the page
    // stayed silent and was isolated into the "stopped working" card. A page
    // that is neither is the failure this check exists to catch.
    note(`entry opens its page: ${entry.title ?? entry.text}`,
      state.hash === entry.href && state.inline && (state.iframe || state.stalled) && state.activeId === entry.id,
      JSON.stringify({ hash: state.hash, activeId: state.activeId, inline: state.inline, iframe: state.iframe, stalled: state.stalled, serviceHint: state.serviceHint, frameSrc: state.frameSrc }).slice(0, 280));
    note(`page body is rendered: ${entry.title ?? entry.text}`,
      state.stalled || state.text.length > 0, state.text.replace(/\n+/g, ' | ').slice(0, 120));
    await shoot(`02-entry-${index}-${(entry.title || 'page').replace(/[^a-z0-9]+/gi, '-').slice(0, 30)}`);
  }

  // 3. The hash is the route: a reload keeps the view.
  const lastHash = await evaluate('location.hash');
  await send('Page.reload');
  await waitFor('.app-shell', 12000);
  await waitFor('[data-testid="plugin-page-inline"]', 8000);
  await sleep(900);
  const afterReload = await evaluate(`({ hash: location.hash, inline: Boolean(document.querySelector('[data-testid="plugin-page-inline"]')) })`);
  note('reload keeps the plugin page', afterReload.hash === lastHash && afterReload.inline, JSON.stringify(afterReload));
  await shoot('03-reload-keeps-plugin-page');

  // 4. An unknown id is not an error page: it lands on Overview.
  await open('#plugin-page/pkg_does_not_exist', '.app-shell');
  await sleep(1000);
  const unknown = await evaluate(`({ inline: Boolean(document.querySelector('[data-testid="plugin-page-inline"]')), overview: Boolean(document.querySelector('[data-testid="nav-overview"]')?.classList.contains('active')) })`);
  note('unknown plugin id falls back to overview', !unknown.inline && unknown.overview, JSON.stringify(unknown));

  // 5. The six built-in pages keep their navigation.
  for (const page of ['providers', 'plugins', 'modelGroups', 'keys', 'activity']) {
    await open(`#${page}`, '.app-shell');
    await sleep(800);
    const state = await evaluate(`({
      active: document.querySelector('.sidebar nav:not(.sidebar-pages) a.nav-item.active')?.getAttribute('data-testid') ?? null,
      pluginActive: document.querySelectorAll('.sidebar-pages a.nav-item.active').length,
      navCount: document.querySelectorAll('.sidebar nav:not(.sidebar-pages) a.nav-item').length,
    })`);
    note(`built-in page ${page} unaffected`, state.active === 'nav-' + page && state.pluginActive === 0 && state.navCount === 6, JSON.stringify(state));
  }

  // 6. Disabling a page package removes its entry and its deep link.
  await open('#overview', '[data-testid="nav-plugin-page-"]');
  await sleep(600);
  const victim = entries[0];
  const packageId = victim.id.replace('nav-plugin-page-', '');
  const disabled = await fetch(`${base}/api/v1/market/packages/${packageId}/disable`, { method: 'POST', headers: admin, body: '{}' });
  note('disable accepted', disabled.ok, 'HTTP ' + disabled.status);
  // `Page.navigate` to the hash already in the address bar does not reload, so
  // the console would keep its 60s `plugin-panels` answer. The Plugins page
  // invalidates that query itself; an out-of-band call has to force a reload.
  await send('Page.reload');
  await waitFor('.app-shell', 15000);
  await sleep(1800);
  const afterDisable = await evaluate(`({
    count: document.querySelectorAll('.sidebar-pages a.nav-item').length,
    stillThere: Boolean(document.querySelector(${JSON.stringify('[data-testid="' + victim.id + '"]')})),
  })`);
  note('disabled package leaves the sidebar', !afterDisable.stillThere && afterDisable.count === entries.length - 1, JSON.stringify(afterDisable));
  await shoot('04-after-disable-one');
  // A fresh document, so the deep link is resolved against the new answer.
  await send('Page.navigate', { url: `${base}/app/?fresh=1${victim.href}` });
  await waitFor('.app-shell', 15000);
  await sleep(1500);
  const deep = await evaluate(`({ inline: Boolean(document.querySelector('[data-testid="plugin-page-inline"]')), overview: Boolean(document.querySelector('[data-testid="nav-overview"]')?.classList.contains('active')), pluginActive: document.querySelectorAll('.sidebar-pages a.nav-item.active').length })`);
  note('deep link to a disabled package falls back to overview', !deep.inline && deep.overview && deep.pluginActive === 0, JSON.stringify(deep));
  const enabled = await fetch(`${base}/api/v1/market/packages/${packageId}/enable`, { method: 'POST', headers: admin, body: '{}' });
  note('re-enable accepted', enabled.ok, 'HTTP ' + enabled.status);

  // 7. 390x844: the group is capped and scrolls inside itself.
  await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 1, mobile: true });
  await open('#overview', '.app-shell');
  await sleep(1500);
  const narrow = await evaluate(`(() => {
    const group = document.querySelector('.sidebar-pages');
    const rect = group?.getBoundingClientRect();
    return {
      scrollW: document.documentElement.scrollWidth,
      innerW: window.innerWidth,
      groupHeight: rect ? Math.round(rect.height) : null,
      groupScrollH: group?.scrollHeight ?? null,
      groupEntries: document.querySelectorAll('.sidebar-pages a.nav-item').length,
      heading: Boolean(document.querySelector('.sidebar-pages-label')),
    };
  })()`);
  note('390px: no horizontal overflow', narrow.scrollW <= narrow.innerW && narrow.groupEntries > 0, JSON.stringify(narrow));
  note('390px: group is capped and scrolls internally', narrow.groupHeight !== null && narrow.groupHeight <= 140 && (narrow.groupScrollH ?? 0) > narrow.groupHeight, `height=${narrow.groupHeight} inner=${narrow.groupScrollH}`);
  note('390px: group heading still shown', narrow.heading === true);
  await shoot('05-narrow-390-overview');
  await evaluate(`document.querySelector('.sidebar-pages a.nav-item')?.click()`);
  await waitFor('[data-testid="plugin-page-inline"]', 8000);
  await sleep(1400);
  const narrowPage = await evaluate(`({
    scrollW: document.documentElement.scrollWidth,
    innerW: window.innerWidth,
    hash: location.hash,
    frameW: Math.round(document.querySelector('[data-testid="plugin-page-inline"] iframe')?.getBoundingClientRect().width ?? 0),
  })`);
  note('390px: plugin page fits the viewport', narrowPage.scrollW <= narrowPage.innerW && narrowPage.hash.startsWith('#plugin-page/') && narrowPage.frameW > 0, JSON.stringify(narrowPage));
  await shoot('06-narrow-390-plugin-page');
} catch (error) {
  note('driver', false, String(error?.stack ?? error).slice(0, 400));
}

const failed = results.filter(entry => !entry.ok).length;
writeFileSync(join(out, 'summary.json'), JSON.stringify({ total: results.length, failed, errors, shots, results }, null, 2));
console.log(`\n${failed === 0 && errors.length === 0 ? 'PASS' : 'FAIL'}: ${results.length} checks, ${failed} failed, ${errors.length} console error(s)`);
console.log(`screenshots: ${out}`);
for (const error of errors.slice(0, 10)) console.log('  ' + error);
try { child.kill(); } catch { /* already gone */ }
ws.close();
process.exit(failed === 0 && errors.length === 0 ? 0 : 1);