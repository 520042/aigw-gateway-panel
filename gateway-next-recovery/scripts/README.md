# Integration scripts

Most scripts in this directory predate the G6 switch and create upstreams through
`POST /api/v1/sources`. That API is retired and now answers
`410 LEGACY_SOURCES_RETIRED`; those scripts will fail at their first source call
by design and must not be used as acceptance evidence.

For new end-to-end checks use Provider connections:

1. `POST /api/v1/provider-connections` with a first-party implementation (for an
   OpenAI-compatible endpoint) or an installed package.
2. `POST /api/v1/provider-connections/:id/sync` to build the catalogue.
3. Call `/v1/chat/completions` with a bare model name (unique connection) or
   `model@pc_...`.
4. Read retained legacy counts from `GET /api/v1/retirement/preview`; this is
   metadata only and never a routing input.

`retirement.rs` and `provider_connections.rs` under
`crates/gateway-control/tests/` are the current in-repo references.

For the M5 smoke test, run `node scripts/observability-integration.mjs <fresh-gatewayd-executable>` from the project directory. It starts its own gateway with a temporary data directory and a loopback mock, creates a Provider connection, and checks metric deltas, correlated stderr request logs for non-streaming Chat, Messages and Responses (success, upstream rate limit and unknown model), and absence of fixture credentials and bodies from the output. It does not use a running gateway or real upstream.

For M0, run `node scripts/provider-model-check-integration.mjs <fresh-gatewayd-executable>`. It checks that catalogue sync makes no Chat call, that one manual check reaches the exact connection, and that valid text, refusal and empty text produce different verdicts. It also checks admin admission, request history and absence of fixture secrets. Optional `--browser` keeps the isolated fixture open for an interactive console check (up to 12 minutes); the old `model-test-e2e.mjs` targets the retired Sources UI and is not evidence for the current console.

For O3, run `node scripts/tool-usage-integration.mjs <fresh-gatewayd-executable>`. Its loopback upstream answers one tool call with fixed usage; the script checks that Chat, Messages and Responses all transport the call and record the usage, and that no tool is ever executed or re-sent.

For M3, run `node scripts/response-map-integration.mjs <fresh-gatewayd-executable>`. This creates a temporary descriptor and Provider connections, then checks mapped Chat, Messages and Responses results, invalid replies, unmapped JSON, unchanged SSE, and journal usage. It owns its loopback listeners and deletes its temporary data on exit.
## Migrated entry / streaming set (2026-12-18)

These five now create Provider connections instead of retired Sources, and each
passes against a fresh `gatewayd` build:

| Script | Checks | What it proves |
|---|---|---|
| `integration.mjs` | 32 | Connection CRUD, SSRF (metadata refused at call time), stream/error/truncation semantics, tool transport, cancel record, key lifecycle, restart durability, DB stores no secrets |
| `anthropic-integration.mjs` | 5 | Anthropic Messages in → OpenAI-shaped upstream → Anthropic out, JSON + SSE + tool_use/tool_result, unsupported fields rejected |
| `aggregate-integration.mjs` | 7 | `streaming_only` implementation aggregates for a non-stream client; truncated/empty-finish/oversized streams refuse; Anthropic entry behaves the same |
| `request-map-integration.mjs` | 4 | `protocol_profile.request_fields` rename/fixed slots reach the upstream; sync keeps its own path; a nested-path map is skipped, not executed |
| `routes-integration.mjs` | 13 | Ambiguity fails closed, alias routes + usage, explicit `model@pc_...` beats aliases, chains fail over, exhausted chain is 409, ghost chains dropped |

Behaviour notes recorded while migrating (current semantics, not regressions):

- The explicit form is `model@pc_...` only. `alias@pc_...` is a model lookup and
  answers `MODEL_NOT_FOUND`; call the bare alias instead.
- A route whose `source_id` names an unknown connection is refused with `400`
  (`INVALID_MODEL_ROUTE`), not `404`.
- `PATCH` with an unknown field is `422` (serde `deny_unknown_fields`), not `400`.
- A connection accepts any `http(s)` base URL; the SSRF policy (link-local /
  metadata ranges) is enforced when a call is made, so the failure surfaces as an
  upstream error rather than at create time.
- Connection model lists are filled by `sync`; `PATCH` can only toggle
  `enabled` (plus credential/capability fields), so "the target lost its model"
  is simulated by disabling the connection.

Still stale: 42 other scripts under `scripts/` (adapter and login fixtures) keep
calling `POST /api/v1/sources` and fail at their first source call by design.

## Second migration batch (2026-12-18, evening)

- `console-flows-e2e.mjs` now drives the Add-connection drawer: platform groups
  (`add-connection-group-*`), provider rows (`add-provider-choose-*`), the
  platform's own sign-in method button (`add-connection-login-password|oauth`)
  and then the unchanged `login-*` step ids. It passes 25 checks: key creation,
  custom-endpoint form (protocol/endpoint/key, no name field), password gating
  and refusal, OAuth code paste and row spacing.
- `scripts/_migrate_sources.py` is the one-shot codemod used for the mechanical
  part (`name` → `display_name`, `plugin_id` → `provider_id` + `implementation_id`,
  `auth_kind: 'bearer'` → `'api_key'`, plus `implementation_kind`/`capabilities`).
  It only touches scripts whose sole legacy call is the create; scripts that also
  PUT/DELETE/sync a source were left alone.
- 20 of the 23 migrated scripts pass: `accio, autoclaw, cloudcode, commandcode,
  console-gating, coze, deepseek, devin, doubao, glm, joycode, kuku, metaso,
  mimo, opencode, orcaterm, qwen, raccoon-lobster, trae, yuanbao`.
- All 23 now pass. Three needed behaviour updates rather than API changes:
  `kiro` (a streaming caller really receives SSE now, so the fixture assembles the
  deltas instead of expecting one JSON body), `monkeycode` (the gateway refuses to
  send ACP's `auto-approve` on the caller's behalf — the fixture now asserts the
  `502 upstream_requires_user_input` refusal and that no decision frame is sent),
  `qoder` (its identity hop is pinned to `https://openapi.qoder.sh` unless a signed-in
  account supplies `identity_host`, so an offline token fails closed; the COSY
  signing and envelope decoding stay unverified without a real account).

## ui-crawl.mjs

`ADMIN_TOKEN=<token> BASE=http://127.0.0.1:18815 PAGES=providers,plugins,modelGroups \
  BUDGET_MS=300000 SHOTS=<dir> node scripts/ui-crawl.mjs` clicks every visible
control on each page once (buttons, tabs, switches, summaries, selects, checkboxes,
row menus), screenshots every dialog/drawer/menu it opens and dismisses it, and
prints one JSON line per page plus console-error / page-exception counts. Reloads a
page whenever a click empties the list (filters, tabs). Only run it against a
throwaway copy of a data directory.
- 18 scripts still reference the retired API (`account-pool, adjust, auth-shapes,
  codex-cline, cookie-auth, device-login, endpoint-probe, import-sources,
  plugin, reverse-proxy, signing, snapshot, ...`); they need a manual pass
  because they combine create with PUT/DELETE/sync or legacy import helpers.
