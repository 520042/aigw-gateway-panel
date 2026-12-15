# M3 runtime PoC (QuickJS)

Standalone spike for the Magpie Provider runtime decision. It is **not** part of
the gateway workspace and is not shipped in the release bundle.

## What it demonstrates

- Loads an unmodified Magpie Provider `index.mjs` (tested with
  `@magpie-community/opencode-river-auth@0.1.1`, MIT) in QuickJS.
- Calls the plugin factory, `config`, `auth.loader` and `provider.models`.
- Runs with a host-provided `fetch`, `AbortSignal`/`AbortController` and
  `getAuth` stub; no `process`, `require`, `node:fs` or arbitrary network.
- Enforces a CPU interrupt and a memory limit.
- A parent process can kill a runaway worker and start a fresh one.

## What it does **not** prove

- The `fetch` allowlist is a JavaScript stub here, not a Rust host mediator.
- The tarball is read from a path and unpacked in memory; it is not yet read from the gateway's `installed_packages` BLOB.
- No gateway routing, Vault, source creation or real upstream call.
- No TLS/DNS/redirect/size policy yet.

## Run

```sh
# Fetch the dist tarball, then extract package/index.mjs to river.mjs
cargo run --release -- river.tgz          # tarball -> module in memory; hooks + limits
cargo run --release -- worker river.tgz   # stdio worker (JSON lines)
cargo run --release -- parent <worker-exe> river.tgz
```

Recorded on 2026-11-27 (Windows/MSVC, rquickjs 0.14):

```
loaded=ok export=RiverPlugin config=ok name=River api=https://api.river.ai/v1 bootstrap_models=6 auth=ok models=2 fetch_calls=2 denied_import=true denied_fetch=true
limits=ok cpu_interrupt=true memory_limit=true ticks=10002
worker=ok load=ok models=2 killed=true restart=ok
```
