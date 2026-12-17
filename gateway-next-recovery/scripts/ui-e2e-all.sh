#!/usr/bin/env bash
# One command for every browser-driven test in this repo.
#
#   ./scripts/ui-e2e-all.sh [gateway-port]
#
# What it runs, and what each layer catches:
#
#   ui-audit.mjs             geometry: overflow / covered / sibling overlap on five
#                            pages and four drawers, at three viewports
#   login-drawer-audit.mjs   the login drawer's loopback hint: same probes, but in a
#                            drawer that has to be opened and started first
#   login-paste-e2e.mjs      real keyboard/mouse input on the pasted-callback form:
#                            did the text arrive, did the request carry the whole URL,
#                            did errors surface, did a duplicate get reported
#   console-flows-e2e.mjs    write paths: key creation (one-time secret!), custom
#                            endpoint's three fields, invalid endpoint, password
#                            login, oauth code paste
#   remaining-flows-e2e.mjs  model route save/delete and the three login windows
#   console-errors-e2e.mjs   what the page *complained about* while doing all of the
#                            above — console.error / uncaught / 5xx
#
# The suites are separate on purpose: a failing layer says what kind of defect it
# is. A geometry failure is not the same diagnosis as a swallowed error.
#
# Every script takes its own admin token from GATEWAY_ADMIN_TOKEN so the secret never
# appears in a *repository file*. The individual scripts still accept --token; this
# wrapper is the only place that forwards it through a command line, which keeps the
# credential out of source control while still letting each script stay standalone.
# (See REQUIREMENTS.md.)
set -uo pipefail

PORT="${1:-18815}"
# The public origin, when there is one. A page that is clean on 127.0.0.1 can still
# log mixed-content or origin errors through the tunnel, so the tunnel pass is worth
# running wherever the console is actually reached. Optional: without it that one
# check reports "skipped" rather than passing silently.
TUNNEL="${GATEWAY_TUNNEL_ORIGIN:-}"
TOKEN="${GATEWAY_ADMIN_TOKEN:-}"
if [ -z "$TOKEN" ]; then
  echo "GATEWAY_ADMIN_TOKEN is not set. Read it from the running gateway's environment," >&2
  echo "and never put it in a command line or a repository file." >&2
  exit 2
fi
# The console sends the token in X-Gateway-Admin; it is short-lived in production.
export GATEWAY_ADMIN_TOKEN

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT" || exit 2

SHOTS="${TMPDIR:-/tmp}/gateway-ui-e2e-$(date +%Y%m%d-%H%M%S)"
mkdir -p "$SHOTS"

FAILED=0
run() {
  local name="$1"; shift
  echo "=== $name"
  if "$@"; then
    echo "--- $name PASS"
  else
    echo "--- $name FAIL"
    FAILED=$((FAILED + 1))
  fi
}

# The default 390x844 pass is the one the operator's phone uses. The other viewports
# are covered by the viewports section of login-paste-e2e and by ui-audit itself.
run "ui-audit (390x844)" node scripts/ui-audit.mjs --port "$PORT" --token "$TOKEN" \
  --width 390 --height 844 --path '#sources' --all-states
run "login-drawer-audit" node scripts/login-drawer-audit.mjs --port "$PORT" --token "$TOKEN"
run "login-paste-e2e" node scripts/login-paste-e2e.mjs --port "$PORT" --token "$TOKEN" --shots "$SHOTS"
run "console-flows-e2e" node scripts/console-flows-e2e.mjs --port "$PORT" --token "$TOKEN" --shots "$SHOTS"
run "remaining-flows-e2e" node scripts/remaining-flows-e2e.mjs --port "$PORT" --token "$TOKEN" --shots "$SHOTS"
run "console-errors-e2e" node scripts/console-errors-e2e.mjs --port "$PORT" --token "$TOKEN" --shots "$SHOTS" ${TUNNEL:+--tunnel "$TUNNEL"}
# The two suites that guard the "free" group and the per-model test: folding,
# add/remove/reorder, the heading test button, latency, and the three honest
# outcomes of a failed test. Listed last because they read the real collected
# catalogue, not just the console's chrome.
run "free-group-e2e" node scripts/free-group-e2e.mjs --port "$PORT" --token "$TOKEN" --shots "$SHOTS"
run "model-test-e2e" node scripts/model-test-e2e.mjs --port "$PORT" --token "$TOKEN" --shots "$SHOTS"

# A manifest next to the screenshots. Without it a green run produces a pile of PNGs
# with no record of which suite made them or on what date — which is exactly how an
# old screenshot gets passed off as current evidence.
{
  echo "# UI E2E evidence"
  echo "date: $(date -Iseconds)"
  echo "gateway port: $PORT"
  echo "tunnel origin: ${TUNNEL:-none (that check reported skipped)}"
  echo "result: $FAILED suite(s) failed"
  echo
  echo "## Suites"
  echo "- ui-audit (390x844): overflow / covered / sibling overlap, 5 pages + 4 drawers"
  echo "- login-drawer-audit: three viewports, loopback hint geometry"
  echo "- login-paste-e2e: real typing + submit + refusal, three viewports"
  echo "- console-flows-e2e: key creation, custom endpoint, password login, oauth code"
  echo "- remaining-flows-e2e: model route save/delete, three login windows"
  echo "- console-errors-e2e: console.error / uncaught / 5xx on 5 pages + drawers + tunnel"
  echo "- free-group-e2e: fold, per-member up/down/remove, reorder persists"
  echo "- model-test-e2e: folded model list, heading test, per-model test + latency, disabled sync on fixed catalogues"
  echo
  echo "## Screenshots"
  find "$SHOTS" -maxdepth 1 -name '*.png' -printf '%f\n' | sort | while read -r f; do echo "- $f"; done
} > "$SHOTS/RESULTS.md"

echo
echo "screenshots: $SHOTS (RESULTS.md)"
if [ "$FAILED" -ne 0 ]; then
  echo "FAIL: $FAILED suite(s) failed"
  exit 1
fi
echo "PASS: all browser-driven suites passed"
