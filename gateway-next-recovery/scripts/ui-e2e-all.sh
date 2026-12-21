#!/usr/bin/env bash
# One command for every browser-driven test in this repo.
#
#   GATEWAY_ADMIN_TOKEN=<token> ./scripts/ui-e2e-all.sh [gateway-port]
#
# What it runs, and what each layer catches:
#
#   ui-audit.mjs             geometry: overflow / covered / sibling overlap on the
#                            six pages and the three drawers of the Provider-era
#                            console, at 390x844 and 1440x900
#   console-errors-e2e.mjs   what the page *complained about* while mounting every
#                            page and opening the drawers — console.error /
#                            uncaught / 5xx / broken requests
#   console-flows-e2e.mjs    write paths through real CDP input events: key
#                            creation (one-time secret!), add-connection drawer's
#                            custom endpoint form, password login, oauth code paste
#   plugin-sidebar-check.mjs the sidebar's "plugin pages" group: every enabled page
#                            package gets an entry, each opens its sandboxed page,
#                            a disabled package leaves the group, 390px stays
#                            readable
#   plugin-page-inner-walk.mjs for one enabled page package, click every control
#                            inside the sandboxed frame and screenshot each step
#                            (opt-in: UI_E2E_INNER=1 UI_E2E_INNER_PKG=<pkg or id>)
#   plugin-page-stall-check.mjs a page that never speaks through the bridge becomes
#                            the "stopped working" card, one that reads does not
#                            (opt-in: UI_E2E_STALL=1; ~30s per enabled page package)
#   ui-crawl.mjs (opt-in)    clicks every visible control on the six pages once
#                            and screenshots every dialog/drawer it opens. Slow
#                            (minutes) and it really toggles switches, so it is
#                            off by default: set UI_E2E_CRAWL=1 against a throwaway
#                            data directory.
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

# The default 390x844 pass is the one the operator's phone uses; the desktop pass
# catches row/table overflows that collapse below 760px.
run "ui-audit (390x844)" node scripts/ui-audit.mjs --port "$PORT" --token "$TOKEN" \
  --width 390 --height 844
run "ui-audit (1440x900)" node scripts/ui-audit.mjs --port "$PORT" --token "$TOKEN" \
  --width 1440 --height 900
run "console-errors-e2e" node scripts/console-errors-e2e.mjs --port "$PORT" --token "$TOKEN" --shots "$SHOTS" ${TUNNEL:+--tunnel "$TUNNEL"}
run "console-flows-e2e" node scripts/console-flows-e2e.mjs --port "$PORT" --token "$TOKEN" --shots "$SHOTS"
# The group only exists when the instance has page packages installed; a bare
# instance has no such row, which the script reports as its own failure.
run "plugin-sidebar-check" node scripts/plugin-sidebar-check.mjs --port "$PORT" --token "$TOKEN" --shots "$SHOTS"
# Clicking inside a sandboxed page only makes sense when the instance has an
# enabled page package and the caller names it; the crawl below already toggles
# switches, so this step is opt-in too.
if [ "${UI_E2E_INNER:-0}" = "1" ] && [ -n "${UI_E2E_INNER_PKG:-}" ]; then
  run "plugin-page-inner-walk" node scripts/plugin-page-inner-walk.mjs --port "$PORT" --token "$TOKEN" \
    --pkg "$UI_E2E_INNER_PKG" --shots "$SHOTS/inner" --max-clicks "${UI_E2E_INNER_CLICKS:-20}"
fi
if [ "${UI_E2E_STALL:-0}" = "1" ]; then
  run "plugin-page-stall-check" node scripts/plugin-page-stall-check.mjs --port "$PORT" --token "$TOKEN" \
    --shots "$SHOTS/stall"
fi
if [ "${UI_E2E_CRAWL:-0}" = "1" ]; then
  run "ui-crawl" env ADMIN_TOKEN="$TOKEN" BASE="http://127.0.0.1:$PORT" SHOTS="$SHOTS" \
    PAGES=overview,providers,plugins,modelGroups,keys,activity BUDGET_MS="${UI_E2E_CRAWL_BUDGET_MS:-420000}" \
    node scripts/ui-crawl.mjs
fi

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
  echo "- ui-audit (390x844 + 1440x900): overflow / covered / sibling overlap, 6 pages + 3 drawers"
  echo "- console-errors-e2e: console.error / uncaught / 5xx on 6 pages + drawers + tunnel"
  echo "- console-flows-e2e: key creation, custom endpoint, password login, oauth code"
  echo "- plugin-sidebar-check: sidebar page-plugin group, per-entry navigation, disable, 390px"
  if [ "${UI_E2E_INNER:-0}" = "1" ] && [ -n "${UI_E2E_INNER_PKG:-}" ]; then
    echo "- plugin-page-inner-walk: click every control inside the sandboxed page of $UI_E2E_INNER_PKG"
  fi
  if [ "${UI_E2E_CRAWL:-0}" = "1" ]; then
    echo "- ui-crawl: every visible control on 6 pages clicked once, dialogs screenshotted"
  fi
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
