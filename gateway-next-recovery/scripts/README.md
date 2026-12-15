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