// A package's gateway request hooks (`magpie.hooks`).
//
// Magpie calls these once per agent request, before its JS middleware:
//
//   onRequest(body, ctx)   may return an object to replace the request body, or
//                          undefined to keep it. Changing the model, streaming,
//                          the client's tools or its tool choice is rolled back by
//                          the caller as a failure.
//   onResponse(reply, ctx) a best-effort completion notification; it cannot
//                          change the reply.
//   onSignIn(event, ctx)   hears that a subscription account must be signed in
//                          again (or is about to end). No token is included.
//
// A hooks file may export only onSignIn. It runs in this isolated child and
// imports nothing outside the package.
//
// argv: <package dir> <entry file>
// stdin: one JSON request per line; stdout: one JSON answer per line.
import { isAbsolute, join } from 'node:path';
import { pathToFileURL } from 'node:url';

const [dir, entry] = process.argv.slice(2);
const write = (value) => process.stdout.write(JSON.stringify(value) + '\n');
console.log = (...args) => console.error(...args);
console.info = console.log;
console.debug = console.log;

const parent = process.ppid;
setInterval(() => {
  try { process.kill(parent, 0); } catch { process.exit(0); }
}, 5000).unref();

let module = null;
async function load() {
  if (!module) {
    const target = isAbsolute(entry) ? entry : join(dir, entry);
    module = await import(pathToFileURL(target).href);
  }
  return module;
}

async function handle(request) {
  const loaded = await load();
  switch (request.op) {
    case 'list':
      return {
        ok: true,
        request: typeof loaded.onRequest === 'function',
        response: typeof loaded.onResponse === 'function',
        signin: typeof loaded.onSignIn === 'function',
      };
    case 'request': {
      if (typeof loaded.onRequest !== 'function') return { ok: true, body: null };
      const timeout = Math.min(30_000, Math.max(100, Number(request.timeoutMs) || 1000));
      const replaced = await loaded.onRequest(request.body, {
        ...(request.ctx || {}),
        // The parent stops waiting at the same budget; this lets a hook that
        // fetches abort instead of running on with nobody listening.
        signal: AbortSignal.timeout(timeout),
      });
      if (replaced === undefined || replaced === null) return { ok: true, body: null };
      if (typeof replaced !== 'object' || Array.isArray(replaced)) {
        throw new Error('onRequest must return an object or undefined');
      }
      return { ok: true, body: replaced };
    }
    case 'response': {
      if (typeof loaded.onResponse === 'function') {
        await loaded.onResponse(request.reply ?? {}, request.ctx || {});
      }
      return { ok: true };
    }
    case 'signin': {
      if (typeof loaded.onSignIn === 'function') {
        await loaded.onSignIn(request.event ?? {}, request.ctx || {});
      }
      return { ok: true };
    }
    case 'ping':
      return { ok: true };
    default:
      throw new Error(`unknown op: ${request.op}`);
  }
}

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
    const id = request.id;
    Promise.resolve()
      .then(() => handle(request))
      .then((result) => write({ id, ...result }))
      .catch((error) =>
        write({ id, ok: false, error: String((error && error.message) || error).slice(0, 300) }),
      );
  }
});
process.stdin.on('end', () => process.exit(0));
