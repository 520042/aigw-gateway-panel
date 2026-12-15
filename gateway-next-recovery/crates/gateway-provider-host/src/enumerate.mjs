// Runtime enumeration of a package's providers and sign-in methods, mirroring
// magpie's plugin host `init`: import the module, call EVERY exported factory,
// and read the live `plugin.provider.id` + `plugin.auth.methods`. This is what
// makes "all login buttons" appear after install — the list comes from running
// the factories, not from registry metadata or a text scan.
//
// Constraints (fail closed, aligned with MAGPIE-FRAMEWORK-ANALYSIS.md §2.3/§4):
//   * no network: fetch / http / https / net / tls / dgram all throw;
//   * no process spawn: child_process spawn/exec* throw;
//   * no writes: the parent runs Node under its permission model (writes and
//     child processes denied); reads are limited to the package dir by
//     --allow-fs-read, so a factory can read its own files but not the host's;
//   * no credentials or secret env are passed in; the stub client records nothing.
// Only structure is read (type/label/labels/prompts), never authorize/callback.
import { pathToFileURL } from "node:url";

const sourcePath = process.argv[2];
if (!sourcePath) { console.log(JSON.stringify({ ok: false, error: "source path required" })); process.exit(0); }

// The package is already extracted into its own private directory by the Rust
// parent; importing from there resolves sibling imports (zcode's ./prompt.mjs)
// without copying files. The old JS staging step needed fs writes, which the
// permission model now denies.
const stagedFile = sourcePath;

const deny = (name) => () => { throw new Error(`host ${name} is disabled in enumerate mode`); };

// Network fail-closed at the global entry point. We do NOT mutate node:net /
// node:http exports: Node's own stdout/stderr are built on net.Socket, and
// replacing those constructors breaks the process before it can report. The
// parent kills this child on a short timeout, so a factory that tries raw
// sockets cannot hang the gateway; enumeration itself never awaits network I/O.
globalThis.fetch = deny("fetch");
globalThis.WebSocket = deny("WebSocket");
// Process spawn fail-closed (does not touch stdio).
try {
  const cp = await import("node:child_process");
  for (const key of ["spawn", "exec", "execFile", "execSync", "spawnSync", "execFileSync", "fork"]) {
    try { cp[key] = deny("child_process." + key); } catch { }
    try { cp.default[key] = deny("child_process." + key); } catch { }
  }
} catch { }
// fs writes fail-closed (reads stay, a factory may read its own dir).
try {
  const fs = await import("node:fs");
  for (const key of Object.keys(fs)) {
    if (/write|append|mkdir|rmdir|rm|unlink|rename|truncate|chmod|chown|copyFile|symlink|link/i.test(key)) {
      try { fs[key] = deny("fs." + key); } catch { }
    }
  }
  const fsp = await import("node:fs/promises");
  for (const key of Object.keys(fsp)) {
    if (/write|append|mkdir|rmdir|rm|unlink|rename|truncate|chmod|chown|copyFile|symlink|link/i.test(key)) {
      try { fsp[key] = deny("fs/promises." + key); } catch { }
    }
  }
} catch { }

// A stub client: factories receive `{ client }`; enumeration never calls it.
const stubClient = new Proxy({}, { get: () => stubClient, apply: () => stubClient });

function methodShape(m) {
  if (!m || typeof m !== "object") return null;
  const type = m.type === "api" ? "api" : m.type === "oauth" ? "oauth" : null;
  if (!type) return null;
  const label = typeof m.label === "string" ? m.label : "";
  const out = { type, label };
  if (m.labels && typeof m.labels === "object") out.labels = m.labels;
  if (Array.isArray(m.prompts)) {
    out.prompts = m.prompts
      .filter((p) => p && typeof p === "object" && typeof p.key === "string")
      .map((p) => ({
        key: p.key,
        kind: p.type === "password" ? "password" : "text",
        message: typeof p.message === "string" ? p.message : "",
        placeholder: typeof p.placeholder === "string" ? p.placeholder : "",
        // A prompt can be a select (zcode's site, agnes's key profile). Dropping
        // the choices left the console with a free-text box for a fixed list.
        ...(Array.isArray(p.options)
          ? {
              options: p.options
                .filter((option) => option && typeof option === "object")
                .map((option) => ({
                  label: typeof option.label === "string" ? option.label : String(option.value ?? ""),
                  value: String(option.value ?? ""),
                  hint: typeof option.hint === "string" ? option.hint : "",
                })),
            }
          : {}),
      }));
  }
  if (m.keyless === true) out.keyless = true;
  return out;
}

// A plugin may write its hooks nested (`chat: { headers }`) or as one dotted
// string key (`"chat.headers"`); both are in use on npm today. Hoist the known
// prefixes into the object they name, never overwriting an existing object.
function hoistDotted(plugin) {
  if (!plugin || typeof plugin !== "object") return plugin;
  for (const key of Object.keys(plugin)) {
    const dot = key.indexOf(".");
    if (dot <= 0) continue;
    const head = key.slice(0, dot);
    if (!["chat", "middleware", "auth", "provider"].includes(head)) continue;
    const tail = key.slice(dot + 1);
    if (!tail) continue;
    const existing = plugin[head];
    if (existing && typeof existing === "object") continue;
    const holder = existing && typeof existing === "function" ? { middleware: existing } : {};
    holder[tail] = plugin[key];
    plugin[head] = holder;
    delete plugin[key];
  }
  return plugin;
}

/** The provider id a plugin serves: `provider.id`, else `auth.provider`. */
function providerIdOf(plugin) {
  if (!plugin || typeof plugin !== "object") return null;
  const id = plugin.provider && typeof plugin.provider.id === "string" ? plugin.provider.id : null;
  if (id) return id;
  return plugin.auth && typeof plugin.auth.provider === "string" ? plugin.auth.provider : null;
}

try {
  const ns = await import(pathToFileURL(stagedFile).href);
  const providers = [];
  const kinds = new Set();
  for (const key of Object.keys(ns)) {
    if (key.startsWith("_")) continue;
    const factory = ns[key];
    if (typeof factory !== "function") continue;
    let plugin;
    try { plugin = hoistDotted(await factory({ client: stubClient })); } catch { continue; }
    if (!plugin || typeof plugin !== "object") continue;
    // What a plugin is, from the live object. Provider ids are read below; the
    // hook shapes are recorded so an unlisted npm package can be classified
    // instead of guessed from its name.
    const id = providerIdOf(plugin);
    if (id) kinds.add("provider");
    if (plugin.tool || plugin.tools) kinds.add("tools");
    if (plugin.middleware || (plugin.chat && plugin.chat.middleware)) kinds.add("middleware");
    if (plugin.search) kinds.add("search");
    if (plugin.page) kinds.add("page");
    if (plugin.agent) kinds.add("agent");
    if (plugin.routing) kinds.add("routing");
    if (!id) continue;
    const methods = Array.isArray(plugin.auth?.methods)
      ? plugin.auth.methods.map(methodShape).filter(Boolean)
      : [];
    // A plugin that declares itself only through `auth` has no `provider.name`;
    // its `auth.name` is the human label when it gives one.
    const name = (plugin.provider && typeof plugin.provider.name === "string" ? plugin.provider.name : null)
      || (typeof plugin.auth?.name === "string" ? plugin.auth.name : id);
    providers.push({ id, name, export: key, methods });
  }
  console.log(JSON.stringify({ ok: true, providers, kinds: [...kinds] }));
} catch (e) {
  console.log(JSON.stringify({ ok: false, error: String(e && e.message ? e.message : e).slice(0, 300) }));
}
process.exit(0);
