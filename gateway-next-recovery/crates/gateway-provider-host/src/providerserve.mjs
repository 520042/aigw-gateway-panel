// A provider package's factory, kept alive for its own timers.
//
// Magpie runs a provider plugin in one long-lived host: the factory runs once and
// anything it starts — a `setInterval` that asks the vendor how busy its models
// are, and reports through `input.magpie.load` — keeps running. This process is
// that host for one package, and **only** that: chat requests still run in their
// own isolated child, so a request never shares state with another request. The
// trade is stated rather than hidden: a provider's own timer works, while state
// a factory sets up for its fetch is not shared with the fetch.
//
// argv: <package dir> <entry file>
// stdin: {"id":n,"op":"ping"|"shutdown"} lines; stdout: one line per answer.
// Load reports go to stderr as `GW-LOAD {json}`, exactly as the chat host does.
import { readFileSync } from 'node:fs';
import { isAbsolute, join } from 'node:path';
import { pathToFileURL } from 'node:url';

const [dir, entry] = process.argv.slice(2);
const write = (value) => process.stdout.write(JSON.stringify(value) + '\n');
// stdout is the control channel; a plugin's logging goes to stderr.
console.log = (...args) => console.error(...args);
console.info = console.log;
console.debug = console.log;

/** `input.magpie.load`, the one magpie API a provider plugin gets. */
function load(provider, loads, options) {
  if (typeof provider !== 'string' || !loads || typeof loads !== 'object' || Array.isArray(loads))
    throw new TypeError('magpie.load(provider, loads) needs a provider name and a model map');
  const accepted = {};
  let count = 0;
  for (const [model, value] of Object.entries(loads)) {
    if (count >= 1000) break;
    if (value === null) { accepted[model] = null; count += 1; continue; }
    if (typeof value !== 'number' || !Number.isFinite(value)) continue;
    accepted[model] = Math.min(10_000, Math.max(0, value));
    count += 1;
  }
  if (count > 0) {
    const account = options && typeof options.account === 'string' ? options.account : null;
    console.error('GW-LOAD ' + JSON.stringify({ provider, loads: accepted, account }));
  }
  return count;
}
const magpie = { load };

// Sign-in is per request and this process has none: a factory that asks for one
// gets nothing, and a timer that needs it simply does not report.
const getAuth = async () => null;
const client = { auth: { set: async () => {} } };
const deny = (name) => () => { throw new Error(`host ${name} disabled`); };
try {
  const cp = await import('node:child_process');
  for (const key of ['spawn', 'exec', 'execFile', 'execSync', 'spawnSync', 'execFileSync', 'fork']) {
    try { cp[key] = deny(key); } catch {}
    try { cp.default[key] = deny(key); } catch {}
  }
} catch {}

// Exit with the parent: an orphaned host would keep the plugin's timers alive
// with nobody reading them. Windows does not end a child with its parent.
const parent = process.ppid;
setInterval(() => {
  try { process.kill(parent, 0); } catch { process.exit(0); }
}, 5000).unref();

let loaded = false;
let factories = [];
async function loadModule() {
  if (loaded) return;
  loaded = true;
  // `entry::resolve` may hand back an absolute path; a relative one is joined.
  const module = await import(pathToFileURL(isAbsolute(entry) ? entry : join(dir, entry)).href);
  for (const key of Object.keys(module)) {
    if (key.startsWith('_') || typeof module[key] !== 'function') continue;
    try {
      // The factory reads its own package; a factory that probes the host
      // filesystem may throw under the permission model, and that must not stop
      // the others.
      const plugin = await module[key]({ client, magpie, getAuth });
      if (plugin && typeof plugin === 'object') factories.push(plugin);
    } catch {}
  }
}

// Start right away: the whole point is that the factory's timers run before any
// request arrives.
loadModule()
  .then(() => write({ ready: true, factories: factories.length }))
  .catch((error) => write({ ready: false, error: String((error && error.message) || error).slice(0, 300) }));

let buffer = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', (chunk) => {
  buffer += chunk;
  let newline;
  while ((newline = buffer.indexOf('\n')) >= 0) {
    const line = buffer.slice(0, newline).trim();
    buffer = buffer.slice(newline + 1);
    if (!line) continue;
    let request;
    try { request = JSON.parse(line); } catch { continue; }
    if (request.op === 'shutdown') {
      write({ id: request.id, ok: true });
      process.exit(0);
    }
    write({ id: request.id, ok: true, factories: factories.length });
  }
});
process.stdin.on('end', () => process.exit(0));
