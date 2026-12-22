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
  SHOTS=<dir> BUDGET_MS=600000 node scripts/ui-crawl.mjs` clicks every visible control
on each listed page once. Per click it writes one JPEG under `SHOTS/<page>/NNN-<testid-or-tag>.jpg`
and one line to `SHOTS/clicks.jsonl` (`{page, step, tag, testid, text, overlay, shot}`), so every
clicked element has a picture to inspect, not only dialogs. It screenshots and dismisses whatever
dialog / drawer / menu a click opens, records console errors and page exceptions, and prints one
JSON line per page; `summary.json` carries `controlsAtLoad`, `clicked`, `remainingUnseen`,
`overlays`, `reloads`, `errors`, `secs` per page. `remainingUnseen: 0` on every page is the
coverage proof.

Candidate identity is `tag|testid|aria-label|text|row-or-item identity` — two lessons pinned here:
a repeated row button with identical text ("详情" × 60) must not collapse into one key, and the
row's request id / item test id is what makes each row distinct. A control that reports its own
state (`aria-pressed` / `aria-expanded`) drops the text from its key: its label flips when it is
clicked ("选择" → "完成"), so the crawl used to click it a second time, put the page back, and
never reach the rows the first click had revealed. CDP calls time out at 25s (a
stuck screenshot otherwise freezes the run silently); a drawer or modal that survives the first
close pass gets a second Escape/close pass so its backdrop does not eat later clicks.

The crawl really clicks switches, so run it against a throwaway copy, and rebuild the copy from a
healthy database before each run: after one pass the preview copy had all 34 connections, 17 of 18
keys and 49 of 55 packages toggled off, and the next crawl saw far fewer controls because rows
collapsed to their disabled state. `SQLite backup API` copies live preview data safely; heal
`provider_connections.enabled`, `access_keys.enabled`, `route_groups.enabled` and one active
version per `installed_packages.package` before starting the instance.

**What a `modelGroups` pass actually touches (2026-12-22 run, `remainingUnseen: 0`):** it clicks
member remove + Save, so a group's member list really shrinks (65 → 2 on `free`); it flips the
group switch (`steady` off → on); it turns the found-groups master switch off; and it clicks the
refresh button, which re-fetches the catalogue (model ids drifted to the `:free` suffix). Undo it
through the API, not by hand:

1. `node groups-snapshot.mjs save before.json` **before** the run, `diff` after.
2. `POST /api/v1/groups/<name>/switch {"on":false}` for any group switched on.
3. `POST /api/v1/groups/found {"on":true}` — the master switch is down after every pass.
4. `PUT /api/v1/groups` with the old member list: `excluded = previous - requested` is cleared.
5. Restart `gatewayd`: startup calls `sync_free_group` and re-collects `free` from the catalogue
   (a PUT alone only keeps the members that still exist, e.g. 7 of 65).
6. The catalogue drift itself cannot be undone — that is the refresh result, not a bug.

## ui-member-drag-check.mjs

`ADMIN_TOKEN=<token> BASE=http://127.0.0.1:18815 FOUND=auto-deepseek-v4.1-flash \
  GROUP=steady SHOTS=<dir> node scripts/ui-member-drag-check.mjs` proves member
reordering in the real console, not in jsdom: a group of the operator's moves a
member by dragging one row onto another (positions renumber, a second drag moves
the right row, Save becomes enabled, and a member row exposes exactly one button
because the grip replaced the per-row arrows) and a **read-only found group**
cannot be saved but a drag opens a draft of the operator's own in exactly the
dropped order, with the notice saying so. Both drafts are cancelled at the end,
so the stored order on the preview instance survives the check; `errors` must
stay empty.

Three traps are pinned in this script:

- **The token is read once, at module load.** Writing `gateway.console.admin`
  into `sessionStorage` and then only changing the hash leaves the loaded module
  with an empty token and the run stops at 「需要认证」. Navigate, write the
  token, then `Page.reload`.
- **Each drag event needs its own task.** `dragstart`, `dragover` and `drop`
  dispatched in one `evaluate` leave React with `dragAt === null` when the drop
  handler runs (state commits after the event), so the drop is declined and the
  check reports `reordered: false`. The script fires them in three evaluations
  ~200ms apart and keeps the `DataTransfer` on `window` so all three share one
  payload; `payload: ['text/plain']` is the proof the `dragstart` handler ran.
- **jsdom has no `DataTransfer`** — the unit tests stub it, this script uses the
  real one Chrome provides.

## activity-export-check.mjs

`ADMIN_TOKEN=<token> BASE=http://127.0.0.1:18815 SHOTS=<dir> \
  node scripts/activity-export-check.mjs` clicks the Activity page's 「导出 CSV」
in a real Chrome with `Browser.setDownloadBehavior` pointed at `SHOTS/downloads`,
then reads the file back: button text/size/disabled state, downloaded byte count,
row count and the header line. Only this proves the three halves agree — the
button, the Blob hand-off to an anchor, and the browser actually writing a file.

**Always run it with a fresh `SHOTS` directory.** The script cannot clear the old
download (`rm` on a Windows temp path is blocked by the safe-delete guard), so a
reused directory makes it read the *previous* run's file and report a plausible
but stale row count. That happened once; the numbers looked fine.

## Real OTLP check (manual, no committed script yet)

Start a local collector on 4318 (any HTTP server that answers `{}` to POST and
logs `authorization` + body), then boot the preview with the three env vars:

    GATEWAY_OTLP_ENDPOINT=http://127.0.0.1:4318/v1/traces \
    GATEWAY_OTLP_HEADERS="authorization=Bearer collector-token" \
    GATEWAY_OTLP_SAMPLE=1

`GET /api/v1/otlp` must show `enabled:true`; `POST /api/v1/otlp/test` returns
`{"ok":true,"delivered":true,...}` and the collector logs the probe span with
`authorization`. A real `/v1/chat/completions` adds its span and bumps `queued`
/ `delivered`. The Activity page then shows the OTLP panel. Restart the preview
without the env vars to return to the default (panel hidden).

## ui-live-panel-shot.mjs

`ADMIN_TOKEN=<token> BASE=http://127.0.0.1:18815 SHOTS=<dir> [WIDTH=390 HEIGHT=844] node scripts/ui-live-panel-shot.mjs`
opens the Activity page, clicks the 「实时」 toggle, waits for the SSE dot to turn
green (`live-toggle-live`), then crops the page heading and the `live-requests`
panel. Two shots per run (`heading-before` / `heading-live`, `live-panel`); the
panel is only rendered while the toggle is on. Verified 1440 (panel 82px, one
recent row) and 390 (panel 108px, the row wraps under the model).

## ui-switch-pages.mjs

`ADMIN_TOKEN=<token> BASE=http://127.0.0.1:18815 SHOTS=<dir> WIDTH=1440 \
  node scripts/ui-switch-pages.mjs` covers the other two of the four call sites
of `.entity-switch`: the Providers page and the Plugins page. For each it finds
the first **visible** switch (`offsetParent !== null`), screenshots the card it
lives in and a close-up of the switch, and records its measured box and checked
state (`34x20`, `providers` on / `plugins` off). `ui-group-editor-sections.mjs`
covers the remaining two (group row, found row).

Two traps it exists to avoid: `querySelector('.entity-switch')` can match one in
a collapsed section whose rect is 0×0 (empty shot), and the Plugins page's first
switch is below the fold, so its elements only become measurable after
`scrollIntoView`.

## ui-group-editor-sections.mjs

`ADMIN_TOKEN=<token> BASE=http://127.0.0.1:18815 GROUP=steady SHOTS=<dir> \
  [WIDTH=1440] node scripts/ui-group-editor-sections.mjs` clips **one image per
block** of a group row instead of one tall page shot: the found-group header and
first found row, the closed header, the members block head and body, a single
member row, the add-model row, the advanced summary, the action row, then each
advanced sub-section (affinity, patterns, nested, accounts, keys, rules), the
whole advanced block, and the row footer. `captureBeyondViewport` plus a clip in
page coordinates means a scrolled block is captured whole.

Why it exists: a whole-page screenshot at 1440 hides the things that actually
broke here — a `<button>` in a column flex block stretched to 1086px and read as
a submit bar, a `▸` glyph at 11px disappeared into the background, and long
provider ids wrapped into rows of three different heights. Each of those is
invisible at page scale and obvious at block scale.

## ui-group-editor-shot.mjs

`ADMIN_TOKEN=<token> BASE=http://127.0.0.1:18815 GROUP=steady SHOTS=<dir> \
  node scripts/ui-group-editor-shot.mjs` opens one group's editor, screenshots it
folded, with the advanced block expanded, and at 390 wide, and prints the numbers
that make the layout claim checkable: `editorHeight`, `rowHeight`,
`advancedOpen`, `advancedSummary`, `descriptionInput`, and
`controlsVisible`/`controlsTotal`. The last pair is the point of the fold: the
advanced controls stay in the DOM (so tests and `ui-crawl` still reach them) but
are not on screen until the summary is clicked — 5 of 61 on a three-member group.

## Third migration batch (2026-12-18, night)

All API-level integration scripts now run against Provider connections; none
calls the retired `/api/v1/sources` surface any more. Pass a freshly built
`gatewayd` executable as the first argument.

| Script | Checks | What it proves now |
|---|---:|---|
| `cookie-auth-integration.mjs` | 4 | cookie transcript accepted as a credential; sync + chat carry it verbatim; a transcript with CRLF is stored but refused at use (`400 source_secret_invalid`) |
| `codex-cline-integration.mjs` | 4 | codex/cline pass-through; `model-check` is a real chat probe and never trusts `/models` |
| `signing-integration.mjs` | 4 | manifest signing recipe verified by the mock upstream on sync and chat |
| `reverse-proxy-integration.mjs` | 5 | declarative reverse-proxy manifest: custom paths + `X-Api-Key` on sync and chat |
| `auth-shapes-integration.mjs` | 11 | Basic auth from `key:secret`, fixed manifest headers, regenerated trace header, WorkBuddy header family, intl site via `X-Domain`; a failed catalogue sync keeps the declared models routable (`502 upstream_invalid_response`) |
| `plugin-integration.mjs` | 13 | schema/profile metadata; unsupported runtime/chat/schema refused before upstream I/O; missing credential → `unconfigured` then `422 CONNECTION_CREDENTIAL_MISSING`; custom path + header placement; sync + model-check; omitted secret preserved by PATCH; implementation immutable (PATCH unknown field 422); `no-stream`/`no-tools` refused before upstream I/O |
| `plugin-identity-integration.mjs` | 4 | manifest edits take effect after restart (cosmetic edit keeps the path, `chat_path` edit moves it, no stale cached identity); second gateway on one data dir refused |
| `snapshot-integration.mjs` | 1 | an in-flight attempt is never retried with a newly bound account token, and never sends it to the old address |
| `subscription-integration.mjs` | 10 | OAuth subscription account: refresh, connection via `credential_ref`, sync, chat, single-flight concurrent refresh (needs separate TCP connections), 401 refresh-once, revoked grant → re-login, restart, expired static token refused, enabled connection blocks account deletion (disabling releases it) |
| `device-login-integration.mjs` | 15 | WorkBuddy device login through to connection → catalogue → `/v1/models` → chat → restart; unbound login reports `model_sync: unavailable / NO_PROVIDER_CONNECTION`; Cline device + register exchange |
| `account-pool-integration.mjs` | 4 | replaces the retired per-source account pool: one account per connection, an ordered group rotates on 429, the cooled member is skipped, restart keeps the group |
| `examples-integration.mjs` | 5 | shipped example manifests all parse/runnable/profile-correct; credential-free example is `ready`, credential-shaped without secret is `unconfigured` and refused at call time; unknown implementation fails sync with `503 PLUGIN_NOT_AVAILABLE` |

Retired (the feature itself was removed in G6 — nothing to test):
`adjust-integration.mjs` (per-source request adjustments; the nearest live
mechanism is a manifest's `protocol_profile.request_fields`, covered by
`request-map-integration.mjs`), `endpoint-probe-integration.mjs` (probe routes
410), `verification-integration.mjs` (batch verification worker; single-model
`model-check` covered by `provider-model-check-integration.mjs`),
`import-sources.mjs` (bulk import of `examples/sources/tier-a.json`, a retired
source concept).

Behaviour notes found while migrating (current semantics):

- `model-check` is non-streaming (`stream:false`) and needs a JSON completion
  with non-empty text; a mock that always answers SSE makes it `failed`
  (`UNEXPECTED_CONTENT_TYPE`).
- A failed catalogue sync (`502 upstream_invalid_response` etc.) keeps the
  connection's last-good / declared models; it never empties the catalogue.
- A connection's `credential_ref` cannot be cleared by PATCH (`""` / `null`
  both mean "keep existing"); the account is released by disabling the
  connection and then deleting the subscription, which clears the reference.
- Concurrent manual refreshes are only coalesced while their version snapshot
  predates the winner's write; pooled keep-alive fetch can serialize them into
  sequential refreshes. The single-flight check opens a fresh TCP connection
  per request.
- `POST /provider-connections` does not require the implementation to exist at
  create time; the refusal surfaces on the first call/sync as
  `503 PLUGIN_NOT_AVAILABLE`.

## Console-era drivers (2026-12-18, same night)

`ui-audit.mjs` and `console-errors-e2e.mjs` were re-based on the current
Provider-era console: six pages (`#overview`, `#providers`, `#plugins`,
`#modelGroups`, `#keys`, `#activity`) and three drawers (Add-connection picker,
Add-connection custom form, Plugin detail) opened by their own test ids
(`provider-new`, `add-connection-custom`, `plugin-open-*`), with the opener
polled until the page's data has loaded. `ui-audit` now also skips the
`group-avatars` stack (22px circles overlapping by -4px on purpose).

`ui-e2e-all.sh` runs the current set: `ui-audit` at 390x844 and 1440x900,
`console-errors-e2e` (+ optional tunnel), `console-flows-e2e`,
`plugin-sidebar-check`, and `ui-crawl` when `UI_E2E_CRAWL=1`.

Retired (drove the removed Sources UI / free-group UI, superseded by the four
suites above): `login-drawer-audit.mjs`, `login-paste-e2e.mjs`,
`model-test-e2e.mjs`, `remaining-flows-e2e.mjs`, `free-group-e2e.mjs`; and the
one-off utilities `create-sources-from-main.py` /
`test-account-model-sync.py`. `ui-probes.mjs` stays as the shared probe library.

## plugin-sidebar-check.mjs

`node scripts/plugin-sidebar-check.mjs --port 18815 --token <admin token>`
drives the sidebar's "plugin pages" group (one entry per enabled page package,
`#plugin-page/<package_id>` as the route) and asserts, in a real browser:

1. the group renders under the six fixed nav items, with its own heading;
2. each entry navigates, mounts the sandboxed frame in the page area, marks
   itself active and shows `插件页面 / <title>` in the breadcrumb;
3. a reload keeps the view (the hash is the route);
4. an unknown id lands on Overview, not an error page;
5. the six built-in pages keep their own entries and never mark a plugin entry
   active;
6. disabling a package removes its entry, and its deep link falls back;
7. at 390x844 the group is capped at 132px and scrolls inside itself, the page
   has no horizontal overflow, and the plugin page still fits.

It writes one JPEG per step plus `summary.json` into `--shots`, and exits
non-zero on a failed check or any console error. It needs an instance that
actually has page packages installed; a bare instance has no group, which the
script reports rather than skipping silently.

Two traps worth knowing, both hit while writing it:

- `Page.navigate` to the hash already in the address bar is a no-op, so the
  console keeps its 60s `plugin-panels` answer. The Plugins page invalidates
  that query itself when it disables a package; an out-of-band
  `POST /market/packages/:id/disable` has to be followed by a real `Page.reload`
  (or a new document) before asserting the entry disappeared.
- The group is `display: grid` below 480px, so a `flex-direction: row`
  override does nothing there; capping `max-height` and letting the group scroll
  is what keeps 16 page entries from pushing the page below the fold.

## plugin-page-inner-walk.mjs

`node scripts/plugin-page-inner-walk.mjs --port 18815 --token <admin token> --pkg <id|name>`
opens `#plugin-page/<id>` in the console, attaches to the sandboxed page's own
CDP target and clicks every visible control inside the frame once, writing a
screenshot per step into `--shots` (default `%TEMP%/gw-plugin-inner-walk`).

Why a CDP target instead of the usual `Runtime.evaluate`: the frame is
`sandbox="allow-scripts"` (opaque origin), so the console cannot read its DOM,
and the page-level `Runtime.executionContextCreated` never reports it. Chrome
lists the frame as a `type: "iframe"` target, and `Target.attachToTarget`
`{flatten: true}` gives a session whose `Runtime.evaluate` runs inside it.

What it asserts: the frame target exists and renders text; visible controls
are found and clicked (`clicked>0`); the frame logs no console error or
exception. `--pkg` accepts the package name and resolves it through
`/market/panels`, so a misspelling fails with "no enabled page package named …"
rather than a blank pick.

Two content notes from the first real run: a page can render fine and still
show its own empty state (`Agent Office`: "the plugin reads your agents'
sessions in magpie's plugin host") because its data comes from a host service
the gateway does not run; that is the plugin's state, not a console defect. And
`@magpie-community/page-coding-daily` needs a host-written `edition.js` bundle
before its report renders — the frame shows its "正在整理本月数据" state until
then, which is the same limitation.
