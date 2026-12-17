// Runs one gateway module's strategies and usage hook, in an isolated child.
//
// Magpie's contract: a package declares `"magpie": { "gateway": "./gw.js" }` (or
// ships a `*.gateway.js`) exporting `strategies = { <name>: (pool, seats, options)
// => [indexes] }` (or an object with `{ order }`) and optionally
// `onUsage(row, options)`. The gateway uses a strategy only to order candidates
// it already filtered; it can neither add one nor change a destination.
//
// Two modes:
//
//   <dir> <entry> <input.json>   one decision, one answer, then exit (the old
//                                shape, kept so a host that cannot be kept warm
//                                still works)
//   <dir> <entry>                serve: one JSON request per line on stdin, one
//                                answer per line on stdout. This is the mode the
//                                gateway keeps open: loading the module once is
//                                what makes a decision fast, and it is what lets
//                                `onUsage` run on its own without a process per
//                                call.
//
// The parent's death closes stdin; a watchdog also exits when the parent is gone,
// because Windows does not end a child with its parent.
import { readFile } from 'node:fs/promises';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

const [dir, entry, inputPath] = process.argv.slice(2);
// stdout is the protocol: anything a plugin prints goes to stderr instead, or a
// stray `console.log` would be read as a reply.
const write = (value) => process.stdout.write(JSON.stringify(value) + '\n');
console.log = (...args) => console.error(...args);
console.info = console.log;
console.debug = console.log;

let module = null;
async function load() {
  if (!module) module = await import(pathToFileURL(join(dir, entry)).href);
  return module;
}

async function handle(input) {
  const loaded = await load();
  const strategies =
    loaded.strategies && typeof loaded.strategies === 'object' ? loaded.strategies : {};
  switch (input.op) {
    case 'list':
      return {
        ok: true,
        strategies: Object.keys(strategies),
        usage: typeof loaded.onUsage === 'function',
      };
    case 'run': {
      const candidate = strategies[input.strategy];
      const run =
        typeof candidate === 'function'
          ? candidate
          : candidate && typeof candidate.order === 'function'
            ? candidate.order
            : null;
      if (!run) throw new Error(`strategy not found: ${input.strategy}`);
      const order = await run(input.pool ?? {}, input.seats ?? [], input.options ?? {});
      return { ok: true, order };
    }
    case 'usage': {
      // Fire-and-forget: the caller does not wait, and a throw here must not
      // affect any request.
      if (typeof loaded.onUsage === 'function') {
        await loaded.onUsage(input.row ?? {}, input.options ?? {});
      }
      return { ok: true };
    }
    case 'ping':
      return { ok: true, strategies: Object.keys(strategies), usage: typeof loaded.onUsage === 'function' };
    default:
      throw new Error(`unknown op: ${input.op}`);
  }
}

async function once() {
  try {
    const input = JSON.parse(await readFile(inputPath, 'utf8'));
    write(await handle(input));
  } catch (error) {
    write({ ok: false, error: String((error && error.message) || error).slice(0, 300) });
  }
}

async function serve() {
  // Exit with the parent: on Windows a dead parent does not end its child, and an
  // orphaned host would keep a plugin's timers alive with nobody reading them.
  const parent = process.ppid;
  setInterval(() => {
    try { process.kill(parent, 0); } catch { process.exit(0); }
  }, 5000).unref();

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
}

if (inputPath) {
  await once();
} else {
  await serve();
}
