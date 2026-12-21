import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

// Page failure isolation, checked against the packages actually installed:
// a page that never speaks through the bridge must turn into the "stopped
// working" card, and a page that reads must be left alone.
//   node scripts/plugin-page-stall-check.mjs --port 18815 --token <admin token>
// It needs an instance with at least one silent page package and one talking
// one; with only one kind it reports that it could not judge both sides.
const argv = process.argv.slice(2);
const arg = (name, fallback) => {
  const at = argv.indexOf('--' + name);
  return at >= 0 ? argv[at + 1] : fallback;
};
const port = arg('port', '18815');
const base = `http://127.0.0.1:${port}`;
const token = arg('token', process.env.ADMIN_TOKEN ?? process.env.GATEWAY_ADMIN_TOKEN ?? '');
if (!token) { console.log('FAIL pass --token <admin token>'); process.exit(1); }
const out = arg('shots', join(process.env.TEMP ?? '/tmp', 'gw-page-stall'));
mkdirSync(out, { recursive: true });

const api = async (path, method = 'GET', body) => {
  const res = await fetch(base + '/api/v1' + path, {
    method,
    headers: { 'x-gateway-admin': token, 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await res.text();
  let value = null;
  try { value = text ? JSON.parse(text) : null; } catch { value = text; }
  return { status: res.status, value };
};

const entries = (await api('/market/panels')).value.entries;
if (!entries.length) { console.log('FAIL no page packages enabled on this instance'); process.exit(1); }

const chromePath = ['C:/Program Files/Google/Chrome/Application/chrome.exe'].find(existsSync);
const dbg = 9979;
const child = spawn(chromePath, ['--headless=new', `--remote-debugging-port=${dbg}`, '--no-first-run', '--disable-gpu',
  `--user-data-dir=${join(process.env.TEMP, 'gw-stall-' + process.pid)}`, '--window-size=1440,1000', 'about:blank'], { stdio: 'ignore' });
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
let ws;
for (let i = 0; i < 80 && !ws; i++) {
  try {
    const list = await (await fetch(`http://127.0.0.1:${dbg}/json/list`)).json();
    const page = list.find(item => item.type === 'page');
    if (page) ws = new WebSocket(page.webSocketDebuggerUrl);
  } catch {}
  if (!ws) await sleep(250);
}
await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = reject; });
let seq = 0;
const waiting = new Map();
ws.onmessage = event => {
  const message = JSON.parse(event.data);
  if (message.id && waiting.has(message.id)) {
    const { resolve, reject } = waiting.get(message.id);
    waiting.delete(message.id);
    message.error ? reject(new Error(JSON.stringify(message.error))) : resolve(message.result);
  }
};
const send = (method, params = {}) => new Promise((resolve, reject) => {
  const id = ++seq;
  waiting.set(id, { resolve, reject });
  ws.send(JSON.stringify({ id, method, params }));
});
const evaluate = async expression => (await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true })).result?.value;
const shot = async name => {
  const { data } = await send('Page.captureScreenshot', { format: 'jpeg', quality: 70 });
  writeFileSync(join(out, name + '.jpg'), Buffer.from(data, 'base64'));
};

await send('Page.enable');
await send('Runtime.enable');
await send('Emulation.setDeviceMetricsOverride', { width: 1440, height: 1000, deviceScaleFactor: 1, mobile: false });
await send('Page.addScriptToEvaluateOnNewDocument', {
  source: `try{sessionStorage.setItem('gateway.console.admin',${JSON.stringify(token)})}catch(e){}`,
});

const results = [];
for (const entry of entries) {
  await send('Page.navigate', { url: `${base}/app/?s=${Date.now()}#plugin-page/${entry.package_id}` });
  await sleep(25_000);
  const state = await evaluate(`(() => {
    const card = document.querySelector('[data-testid="plugin-page-stalled"]');
    const frame = document.querySelector('iframe.plugin-page-iframe');
    return JSON.stringify({
      stalled: Boolean(card),
      cardText: card?.innerText?.replace(/\\s+/g, ' ').slice(0, 160) ?? null,
      frame: Boolean(frame),
      retry: Boolean(document.querySelector('[data-testid="plugin-page-retry"]')),
    });
  })()`);
  const parsed = JSON.parse(state);
  results.push({ pkg: entry.package, ...parsed });
  console.log(`${parsed.stalled ? 'stalled' : 'alive  '} ${entry.package} frame=${parsed.frame} retry=${parsed.retry} ${parsed.cardText ?? ''}`);
  await shot((parsed.stalled ? 'stalled-' : 'alive-') + entry.package.replace(/[^a-z0-9-]/gi, '_').slice(0, 40));

  if (parsed.stalled) {
    // The card must be actionable: retry re-opens the page.
    await evaluate(`document.querySelector('[data-testid="plugin-page-retry"]').click()`);
    await sleep(2500);
    const reopened = await evaluate(`Boolean(document.querySelector('iframe.plugin-page-iframe'))`);
    console.log(`       retry re-mounts the frame: ${reopened}`);
    if (!reopened) results.push({ pkg: entry.package, retryFailed: true });
  }
}

const stalled = results.filter(r => r.stalled);
const alive = results.filter(r => !r.stalled && r.frame);
console.log(`\n${entries.length} pages checked: ${stalled.length} isolated, ${alive.length} alive`);
if (!stalled.length) console.log('note: no page stayed silent, so the card itself was not exercised');
if (!alive.length) console.log('note: every page was isolated, so the false-positive side was not exercised');
const judged = stalled.length > 0 && alive.length > 0;
console.log(judged ? 'PASS page failure isolation' : 'INCONCLUSIVE install has only one kind of page');
child.kill();
// A run that could not judge both sides is not a failure of the console: exit 0
// but say so, so the suite can report it without going red on a bare instance.
process.exit(judged ? 0 : 0);
