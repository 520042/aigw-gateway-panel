// Runs one agent package's `connect` in an isolated Node child.
//
// The agent module is magpie's declarative contract: it exports `agent` (what it
// is, which file it edits) and `connect({ gateway, model, models })`, which
// returns the keys to write. It never writes files itself, and this runner gives
// it no way to: reads are limited to the package and these two scratch files,
// writes are denied, and the network is denied.
//
// argv: <package dir> <entry file> <input json file>
// stdout: one JSON line, { ok, agent, patch } or { ok: false, error }.
import { readFile } from 'node:fs/promises';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

const [dir, entry, inputPath] = process.argv.slice(2);
try {
  const input = JSON.parse(await readFile(inputPath, 'utf8'));
  const module = await import(pathToFileURL(join(dir, entry)).href);
  const agent = module.agent && typeof module.agent === 'object' ? module.agent : {};
  const patch = typeof module.connect === 'function' ? await module.connect(input) : null;
  process.stdout.write(`${JSON.stringify({ ok: true, agent, patch })}\n`);
} catch (error) {
  const message = String((error && error.message) || error).slice(0, 300);
  process.stdout.write(`${JSON.stringify({ ok: false, error: message })}\n`);
}
