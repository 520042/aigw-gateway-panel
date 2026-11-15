// Bulk-onboard the Tier-A source list into a running gateway.
//
// The list in `examples/sources/tier-a.json` is CONFIGURATION ONLY — it carries
// an id, a display name, a base URL and an optional static model list. It never
// carries a credential, and this script will not invent one.
//
// Keys are read from the environment, one variable per source:
//
//   GATEWAY_SRC_API_302AI=<key>       # from id `api-302ai`
//   GATEWAY_SRC_API_GEMINI=<key>      # from id `api-gemini`
//
// The rule for the variable name: `GATEWAY_SRC_` + the id, upper-cased, with
// every non-alphanumeric character replaced by `_`. A source whose variable is
// absent is skipped, not imported with an empty secret. That distinction
// matters: a bearer source with no key would be created and then fail every
// call, which looks like an upstream outage rather than a missing setup step.
//
// Usage:
//   node scripts/import-sources.mjs --url http://127.0.0.1:8830 \
//        --token "$GATEWAY_ADMIN_TOKEN" [--dry-run] [--only api-deepseek,...]
//
// Exit code is non-zero if any attempted import failed, so this is usable in a
// setup script.
import { readFile } from 'node:fs/promises';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const listPath = join(root, 'examples', 'sources', 'tier-a.json');

function parseArgs(argv) {
  const args = { url: 'http://127.0.0.1:8830', token: '', dryRun: false, only: null };
  for (let i = 0; i < argv.length; i++) {
    const flag = argv[i];
    if (flag === '--url') args.url = argv[++i];
    else if (flag === '--token') args.token = argv[++i];
    else if (flag === '--dry-run') args.dryRun = true;
    else if (flag === '--only') args.only = new Set(String(argv[++i]).split(',').map(s => s.trim()).filter(Boolean));
    else if (flag === '--help' || flag === '-h') {
      console.log('Usage: node scripts/import-sources.mjs [--url URL] [--token TOKEN] [--dry-run] [--only id,id]');
      process.exit(0);
    } else {
      console.error(`Unknown argument: ${flag}`);
      process.exit(2);
    }
  }
  return args;
}

/** Environment variable that holds this source's key. */
export function keyVariable(id) {
  return `GATEWAY_SRC_${id.toUpperCase().replace(/[^A-Z0-9]/g, '_')}`;
}

const args = parseArgs(process.argv.slice(2));
const token = args.token || process.env.GATEWAY_ADMIN_TOKEN || '';
if (!token) {
  console.error('An admin token is required: pass --token or set GATEWAY_ADMIN_TOKEN.');
  process.exit(2);
}

const list = JSON.parse(await readFile(listPath, 'utf8'));
const entries = list.sources.filter(source => !args.only || args.only.has(source.id));
if (!entries.length) {
  console.error('Nothing selected.');
  process.exit(2);
}

const headers = { 'x-gateway-admin': token, 'content-type': 'application/json' };
const api = async (path, method = 'GET', body) => {
  const response = await fetch(args.url.replace(/\/$/, '') + '/api/v1' + path, {
    method, headers, body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await response.text();
  let value = null;
  try { value = text ? JSON.parse(text) : null; } catch { value = text; }
  return { status: response.status, value };
};

// Read the existing set once so a second run updates instead of duplicating:
// two sources pointing at the same base URL would make every model ambiguous,
// and AMBIGUOUS_MODEL is a confusing way to learn you imported twice.
const existing = await api('/sources');
if (existing.status !== 200) {
  console.error(`Could not read sources: HTTP ${existing.status} ${JSON.stringify(existing.value)}`);
  process.exit(1);
}
const byBaseUrl = new Map(existing.value.map(source => [source.base_url, source]));

let created = 0, updated = 0, skipped = 0, failed = 0;
const failures = [];

for (const entry of entries) {
  const variable = keyVariable(entry.id);
  const secret = process.env[variable];
  if (!secret) {
    // No key: report why, and do not create a source that cannot work.
    skipped++;
    console.log(`SKIP  ${entry.id.padEnd(24)} no ${variable}`);
    continue;
  }
  const current = byBaseUrl.get(entry.base_url);
  const body = {
    name: entry.name,
    base_url: entry.base_url,
    auth_kind: 'bearer',
    plugin_id: 'openai-compatible',
    enabled: true,
    allow_private: false,
    models: entry.models,
    secret,
    clear_secret: false,
  };
  if (args.dryRun) {
    console.log(`DRY   ${entry.id.padEnd(24)} ${current ? 'update' : 'create'} ${entry.base_url}`);
    continue;
  }
  const result = current
    ? await api(`/sources/${current.id}`, 'PUT', body)
    : await api('/sources', 'POST', body);
  const ok = current ? result.status === 200 : result.status === 201;
  if (ok) {
    current ? updated++ : created++;
    console.log(`${current ? 'UPD  ' : 'NEW  '} ${entry.id.padEnd(24)} ${entry.base_url}`);
  } else {
    failed++;
    const code = result.value?.error?.code ?? `HTTP ${result.status}`;
    failures.push(`${entry.id}: ${code}`);
    console.log(`FAIL  ${entry.id.padEnd(24)} ${code}`);
  }
}

console.log(`\ncreated=${created} updated=${updated} skipped=${skipped} failed=${failed}`);
if (skipped > 0) {
  console.log('Skipped sources need their own API key in the matching environment variable.');
  console.log('A skipped source is NOT imported: an upstream with no credential would fail every call.');
}
if (failures.length) {
  console.log('\nFailures:');
  for (const line of failures) console.log(`  ${line}`);
  process.exit(1);
}
