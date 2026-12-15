// Package hook runner (magpie plugin host equivalent), isolated Node child.
// op=chat runs auth.loader's signing fetch; other ops call the matching hook
// (usage/checkin/options/import/tools/middleware/search). The gateway supplies
// the credential; a refresh saved via client.auth.set is reported back.
// Network must be http(s); the origin is not pinned because a package may
// legitimately reach more than one host (magpie does not pin it either).
// Parent kills on timeout.
import { pathToFileURL } from "node:url";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const req = JSON.parse(readFileSync(process.argv[2], "utf8"));
const { dir, providerId, auth, request, op } = req;

let savedAuth = null;
const getAuth = async () => auth;
const client = { auth: { set: async (v) => { savedAuth = v; } } };
const deny = (n) => () => { throw new Error(`host ${n} disabled`); };
try {
  const cp = await import("node:child_process");
  for (const k of ["spawn", "exec", "execFile", "execSync", "spawnSync", "execFileSync", "fork"]) {
    try { cp[k] = deny(k); } catch {}
    try { cp.default[k] = deny(k); } catch {}
  }
} catch {}

// stdout is the protocol: one JSON line per frame, read as they arrive. A
// plugin's own console.log would land in the same stream and be read as a frame
// — a stray line at best, a forged `ok` at worst. Magpie sends a plugin's output
// to stderr for the same reason, so do that before the package is even imported.
const writeFrame = (v) => process.stdout.write(JSON.stringify(v) + "\n");
console.log = (...args) => console.error(...args);
console.info = console.log;
console.debug = console.log;

const out = (v) => { writeFrame(v); process.exit(0); };

/**
 * `input.magpie`, the one magpie API a provider plugin gets on top of OpenCode's.
 *
 * `load(provider, loads, {account})` is how a plugin says how busy the vendor is:
 * a percent of what it serves at once, past 100 when it queues, `null` when the
 * plugin no longer knows. The host forwards a report on stderr so the gateway can
 * reorder candidates ("busy models last") without the report ever entering the
 * answer. It is a no-op if the gateway never reads stderr, so an older parent
 * keeps working.
 */
function load(provider, loads, options) {
  if (typeof provider !== "string" || !loads || typeof loads !== "object" || Array.isArray(loads))
    throw new TypeError("magpie.load(provider, loads) needs a provider name and a model map");
  const accepted = {};
  let count = 0;
  for (const [model, value] of Object.entries(loads)) {
    if (count >= 1000) break;
    if (value === null) { accepted[model] = null; count += 1; continue; }
    if (typeof value !== "number" || !Number.isFinite(value)) continue;
    accepted[model] = Math.min(10_000, Math.max(0, value));
    count += 1;
  }
  if (count > 0) {
    const account = options && typeof options.account === "string" ? options.account : null;
    // One line, tagged, so the parent can pick it out of whatever else the
    // plugin logged on stderr.
    console.error("GW-LOAD " + JSON.stringify({ provider, loads: accepted, account }));
  }
  return count;
}
const magpie = { load };

// Which file is the module is the package's decision (`exports`, `main`, or a
// bare `index.*`); the Rust parent resolved it while extracting and passed it in.
// Falling back to index.mjs keeps an older parent's input working.
const entryFile = (typeof req.entry === "string" && req.entry) || join(dir, "index.mjs");

/**
 * Hoist flat dotted keys (`"chat.headers": fn`) into the object they name.
 *
 * A plugin may write its hooks either nested (`chat: { headers }`) or as one
 * string key; both are in use on npm today. Only known hook prefixes are
 * hoisted, and an existing object key is never overwritten, so a package that
 * uses both spellings keeps the nested one.
 */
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

async function main() {
  // A package may name several entries for different hosts. Its `exports["."]`
  // can be an OpenCode 2.x helper with no plugin factory (OrcaTerm, Agnes),
  // while the magpie/OpenCode 1.x factories live in `main` or `index.mjs`.
  // Load every declared entry and keep the plugin objects; the first file that
  // yields nothing simply contributes nothing.
  const candidates = Array.isArray(req.entries) && req.entries.length ? req.entries : [entryFile];
  const plugins = [];
  for (const file of candidates) {
    let ns;
    try { ns = await import(pathToFileURL(file).href); } catch { continue; }
    for (const key of Object.keys(ns)) {
      if (key.startsWith("_") || typeof ns[key] !== "function") continue;
      let p; try { p = hoistDotted(await ns[key]({ client, magpie })); } catch { continue; }
      if (p && typeof p === "object") plugins.push(p);
    }
  }
  const plugin = plugins.find((p) => providerIdOf(p) === providerId) || plugins[0];
  const pluginExact = !!plugins.find((p) => providerIdOf(p) === providerId);

  if (op === "chat") {
    if (!plugin) return out({ ok: false, error: "provider not found" });
    const cfg = { provider: {} };
    if (typeof plugin.config === "function") await plugin.config(cfg);
    const declared = cfg.provider[providerId] || {};
    const baseURL = declared.api || declared.baseURL || declared.base_url || "";
    const origin = baseURL ? new URL(baseURL).origin : "";
    let loaderOut = {};
    if (plugin.auth && typeof plugin.auth.loader === "function")
      loaderOut = (await plugin.auth.loader(getAuth, { id: providerId, magpie })) || {};
    const fetchFn = typeof loaderOut.fetch === "function" ? loaderOut.fetch : globalThis.fetch;
    const realFetch = globalThis.fetch;
    const httpOnly = (what) => async (input, init) => {
      const url = typeof input === "string" ? input : (input instanceof URL ? input.href : input.url);
      // A package may call any http(s) host (sign-in metadata, a separate API
      // gateway); only non-network schemes are refused.
      if (!/^https?:\/\//i.test(url)) throw new Error(`${what} fetch must be http(s)`);
      return realFetch(input, init);
    };
    globalThis.fetch = httpOnly("chat");
    // The URL OpenCode would build. A model's own `api.url` wins over a
    // provider-wide base: packages such as WorkBuddy serve chats at
    // `<endpoint>/v2` and Messages at `<endpoint>/v1` and declare both per
    // model, while their loader returns `baseURL: ""` on purpose. Using the
    // provider base alone sent the chat to `/chat/completions` and earned 400.
    const modelId = request && request.body && request.body.model;
    const model = modelId && declared.models ? declared.models[modelId] : null;
    const modelApi = model && model.api;
    const modelBase = typeof modelApi === "string" ? modelApi : (modelApi && modelApi.url) || "";
    const apiPath = (request && request.path) || "/chat/completions";
    const trimBase = (value) => (typeof value === "string" ? value.replace(/\/+$/, "") : "");
    const target = (trimBase(loaderOut.baseURL) || trimBase(modelBase) || trimBase(baseURL) || origin) + apiPath;
    if (!/^https?:\/\//.test(target)) {
      // No base URL came from the loader or the provider config. Name the auth
      // shape (never the credential) so a signed-in account with a missing key
      // is distinguishable from a package whose loader simply did not answer.
      return out({
        ok: false,
        error: "loader returned no base URL (auth type " + (auth && auth.type || "none")
          + ", key " + (auth && auth.key ? "present" : "absent")
          + ", access " + (auth && auth.access ? "present" : "absent") + ")",
      });
    }
    const headers = { "content-type": "application/json", ...(loaderOut.headers || {}) };
    // magpie's loader answers `{baseURL, apiKey, headers}` (OpenCode's shape);
    // the key belongs in Authorization unless the loader supplied its own.
    if (typeof loaderOut.apiKey === "string" && loaderOut.apiKey
        && !headers.authorization && !headers.Authorization) {
      headers.authorization = "Bearer " + loaderOut.apiKey;
    }
    const resp = await fetchFn(target, { method: "POST", headers, body: JSON.stringify(request.body || {}) });
    const ctype = resp.headers.get("content-type") || "application/json";
    const saved = () => savedAuth && savedAuth.body ? savedAuth.body : savedAuth;
    // A stream is forwarded frame by frame as it arrives. Buffering it with
    // resp.text() would hold the whole answer until the vendor finished, so a
    // client asking for a stream would see one late lump — not a stream.
    if (ctype.startsWith("text/event-stream") && resp.body) {
      const emit = (v) => process.stdout.write(JSON.stringify(v) + "\n");
      emit({ ok: true, stream: true, status: resp.status, contentType: ctype });
      const decoder = new TextDecoder();
      for await (const chunk of resp.body) {
        emit({ chunk: decoder.decode(chunk, { stream: true }) });
      }
      const tail = decoder.decode();
      if (tail) emit({ chunk: tail });
      emit({ done: true, savedAuth: saved() });
      process.exit(0);
    }
    const text = await resp.text();
    return out({ ok: true, status: resp.status, contentType: ctype, body: text, savedAuth: saved() });
  }

  if (op === "action") {
    // magpie auth.action(getAuth, provider, { id, signal }): runs only because
    // the user pressed a button, never on a timer or a reading.
    if (!plugin || !plugin.auth || typeof plugin.auth.action !== "function")
      return out({ ok: false, error: "no action hook" });
    const actionId = request && request.id;
    if (typeof actionId !== "string" || !actionId)
      return out({ ok: false, error: "action id is required" });
    const r = await plugin.auth.action(getAuth, { id: providerId }, {
      id: actionId,
      signal: AbortSignal.timeout(25_000),
    });
    return out({ ok: true, result: r ?? null, savedAuth });
  }

  if (op === "usage" || op === "checkin") {
    if (!plugin || !plugin.auth || typeof plugin.auth[op] !== "function")
      return out({ ok: false, error: `no ${op} hook` });
    const r = await plugin.auth[op](getAuth, { id: providerId });
    return out({ ok: true, result: r ?? null, savedAuth });
  }

  if (op === "models") {
    // The account's own list, as the vendor's client asks it (magpie
    // provider.models(provider, { auth })). Runs in Node so a package that
    // imports node:* can sign its catalogue request; the QuickJS models mode
    // cannot, which left a signed-in account with no models.
    if (!plugin) return out({ ok: false, error: "provider not found" });
    const cfg = { provider: {} };
    if (typeof plugin.config === "function") await plugin.config(cfg);
    const declared = cfg.provider[providerId] || {};
    const realFetch = globalThis.fetch;
    globalThis.fetch = async (input, init) => {
      const url = typeof input === "string" ? input : (input instanceof URL ? input.href : input.url);
      if (!/^https?:\/\//i.test(url)) throw new Error("models fetch must be http(s)");
      return realFetch(input, init);
    };
    // `provider.models(models, { auth })` gets the provider object the config
    // hook declared (id, npm, api, models, options), not just `{models}`: the
    // packages read `provider.api`/`provider.npm` to decide how to fetch, and a
    // bare bootstrap object made every live list come back empty.
    const provider = { ...declared, id: declared.id || providerId, models: declared.models || {} };
    let rows = {};
    if (plugin.provider && typeof plugin.provider.models === "function") {
      rows = (await plugin.provider.models(provider, { auth })) || {};
    } else {
      rows = declared.models || {};
    }
    const models = Object.entries(rows).map(([id, row]) => ({
      id,
      name: (row && row.name) || id,
      context_window: (row && row.limit && row.limit.context) ?? (row && row.context_window) ?? null,
      max_output_tokens: (row && row.limit && row.limit.output) ?? (row && row.max_output_tokens) ?? null,
      modalities: (row && row.modalities && row.modalities.input) || ["text"],
      reasoning: !!(row && row.reasoning),
      free: !!(row && row.free),
      rate: (row && (row.rate ?? row.price_factor ?? row.priceFactor)) || 0,
    }));
    return out({ ok: true, models, savedAuth: savedAuth && savedAuth.body ? savedAuth.body : savedAuth });
  }

  if (op === "auth") {
    // Package-owned sign-in (magpie `auth.methods[].authorize`). The method list
    // is filtered exactly as the enumerator does, so a method index the console
    // read there selects the same method here.
    if (!plugin || !pluginExact) return out({ ok: false, error: "provider not found" });
    const raw = plugin.auth && Array.isArray(plugin.auth.methods) ? plugin.auth.methods : [];
    const methods = raw.filter((m) => m && (m.type === "api" || m.type === "oauth"));
    const m = methods[Number(request && request.method_index)];
    if (!m) return out({ ok: false, error: "login method not found" });
    if (m.type === "api") {
      return out({
        ok: true, kind: "api",
        label: typeof m.label === "string" ? m.label : "",
        placeholder: typeof m.placeholder === "string" ? m.placeholder : "",
        prompts: Array.isArray(m.prompts) ? m.prompts : [],
      });
    }
    if (typeof m.authorize !== "function") return out({ ok: false, error: "login method cannot be started" });
    // Auth requests leave the package's own directory: a sign-in page and its
    // token endpoint are not the provider's API origin, so the chat/models
    // origin guard does not apply here.
    let flow;
    try {
      flow = await m.authorize((request && request.inputs) || {}, { signal: AbortSignal.timeout(15 * 60_000) });
    } catch (e) {
      return out({ ok: false, error: String(e && e.message ? e.message : e).slice(0, 300) });
    }
    if (!flow || flow.type === "failed") {
      return out({ ok: false, error: String(flow && flow.error ? flow.error : "sign-in failed").slice(0, 300) });
    }
    if (typeof flow.url !== "string" || !flow.url) {
      return out({ ok: false, error: "login gave no authorization page" });
    }
    const mode = flow.method === "code" ? "code" : "auto";
    process.stdout.write(JSON.stringify({
      ok: true, status: "flow", url: flow.url,
      instructions: typeof flow.instructions === "string" ? flow.instructions : "",
      method: mode,
    }) + "\n");
    const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    if (typeof flow.callback !== "function") {
      return out({ ok: false, error: "login gave no completion step" });
    }
    let result;
    try {
      if (mode === "code") {
        // The operator pastes the code into the console, which writes it here.
        // Polling this file keeps the package's callback closure in this process
        // without a second bridge from the console into the host.
        const codeFile = request && request.code_file;
        if (typeof codeFile !== "string" || !codeFile) {
          return out({ ok: false, error: "this sign-in needs a pasted code, but no code channel was provided" });
        }
        const { readFileSync } = await import("node:fs");
        const deadline = Date.now() + 15 * 60_000;
        let code = "";
        while (Date.now() < deadline) {
          try {
            code = String(readFileSync(codeFile, "utf8")).trim();
          } catch {}
          if (code) break;
          await sleep(250);
        }
        if (!code) {
          return out({ ok: false, error: "the authorization code was not entered; start the sign-in again" });
        }
        result = await flow.callback(code);
      } else {
        result = await flow.callback();
      }
    } catch (e) {
      return out({ ok: false, error: String(e && e.message ? e.message : e).slice(0, 300) });
    }
    if (!result || result.type !== "success") {
      return out({ ok: false, error: String(result && result.error ? result.error : "sign-in did not complete").slice(0, 300) });
    }
    return out({ ok: true, status: "success", account: result });
  }

  if (op === "refresh") {
    // Package-owned renewal (magpie auth.refresh). The package returns the new
    // credential fields, or `signIn:"expired"` when only a new sign-in helps.
    if (!plugin || !pluginExact) return out({ ok: false, kind: "failed", error: "provider not found" });
    if (!plugin.auth || typeof plugin.auth.refresh !== "function")
      return out({ ok: true, kind: "not_refreshable" });
    let renewed;
    try {
      renewed = await plugin.auth.refresh(auth);
    } catch (e) {
      return out({ ok: false, kind: "failed", error: String(e && e.message ? e.message : e).slice(0, 300) });
    }
    if (renewed && renewed.signIn === "expired") return out({ ok: true, kind: "expired" });
    if (!renewed || typeof renewed !== "object") return out({ ok: true, kind: "not_refreshable" });
    const next = {
      ...(auth && typeof auth === "object" ? auth : {}),
      ...renewed,
      type: renewed.type || (auth && auth.type) || "oauth",
    };
    return out({ ok: true, kind: "refreshed", auth: next, savedAuth: savedAuth && savedAuth.body ? savedAuth.body : savedAuth });
  }

  if (op === "authflags") {
    const a = (plugin && plugin.auth) || {};
    return out({ ok: true, keepAlive: a.keepAlive !== false, single: a.single === true });
  }

  if (op === "options") {
    const opts = (plugin && plugin.auth && Array.isArray(plugin.auth.options)) ? plugin.auth.options : [];
    return out({ ok: true, options: opts });
  }

  if (op === "import") {
    if (!plugin || !plugin.auth || typeof plugin.auth.import !== "function")
      return out({ ok: false, error: "no import hook" });
    const r = await plugin.auth.import(request.texts || [], {});
    return out({ ok: true, results: Array.isArray(r) ? r : [r], savedAuth });
  }

  if (op === "tools") {
    const tools = [];
    for (const p of plugins) {
      const t = p.tool || (p.tools ? p.tools : null);
      if (t && typeof t === "object") for (const [name, def] of Object.entries(t))
        tools.push({ name, description: def && def.description || "", plugin: p.provider && p.provider.id });
    }
    return out({ ok: true, tools });
  }

  if (op === "toolcall") {
    for (const p of plugins) {
      const t = p.tool || p.tools;
      if (t && t[request.name] && typeof t[request.name].execute === "function") {
        const r = await t[request.name].execute(request.args || {}, {});
        return out({ ok: true, result: typeof r === "string" ? r : (r && r.output) ?? JSON.stringify(r) });
      }
    }
    return out({ ok: false, error: "tool not found" });
  }

  if (op === "middleware") {
    for (const p of plugins) {
      const mw = p.middleware || (p.chat && p.chat.middleware);
      if (typeof mw === "function") {
        const r = await mw(request.body || {}, {});
        return out({ ok: true, body: r ?? request.body });
      }
    }
    return out({ ok: true, body: request.body });
  }

  if (op === "searchlist") {
    const searches = [];
    for (const p of plugins) {
      const s = p.search;
      if (s && typeof s === "object") for (const [id, def] of Object.entries(s))
        if (def && typeof def.execute === "function")
          searches.push({ id, name: (typeof def.name === "string" && def.name) || id });
    }
    return out({ ok: true, searches });
  }

  if (op === "search") {
    for (const p of plugins) {
      const s = p.search;
      if (s && typeof s === "object") for (const [id, def] of Object.entries(s))
        if (def && typeof def.execute === "function") {
          const r = await def.execute({ query: request.query, count: request.count || 6 }, {});
          return out({ ok: true, id, results: r });
        }
    }
    return out({ ok: false, error: "no search hook" });
  }

  return out({ ok: false, error: "unknown op " + op });
}
main().catch((e) => out({ ok: false, error: String(e && e.message ? e.message : e).slice(0, 300) }));
