#!/bin/bash
# Keep a DevBridge tunnel alive.
#
#   DEVBRIDGE_KEY=... ./scripts/tunnel-supervisor.sh [tunnel-id] [port]
#
# Why a loop: `devbridge host` exits by itself after five failed reconnects, and
# because it is normally started in the background nothing notices — the tunnel
# stops answering while the gateway keeps serving. The failure is invisible from
# the machine that runs it, which is exactly why it goes unnoticed for hours.
#
# Two details that each cost an outage:
#
#   * The long-lived API key must never reach a command line. `ps` and
#     `Win32_Process.CommandLine` both show it, so anyone who can list processes
#     reads the credential. A short-lived JWT is minted with `token --scope host`
#     and passed to `host` instead; it expires on its own.
#   * A restart must wait. Right after a tunnel exits, the cloud side still holds
#     the previous session and answers `host already connected for this tunnel`;
#     retrying immediately produces five failures and another exit. Twenty seconds
#     lets it lapse.
set -u
KEY="${DEVBRIDGE_KEY:-}"
TUNNEL="${1:-apm67uku}"
PORT="${2:-18815}"
BIN="${DEVBRIDGE_BIN:-$HOME/.huawei/bin/devbridge.exe}"
RETRY="${RETRY_SECONDS:-20}"

if [ -z "$KEY" ]; then
  echo "DEVBRIDGE_KEY is not set; it is read from the environment and never stored." >&2
  exit 2
fi
if [ ! -x "$BIN" ]; then
  echo "DevBridge binary not found at $BIN (override with DEVBRIDGE_BIN)." >&2
  exit 2
fi

echo "[supervisor] tunnel=$TUNNEL port=$PORT bin=$BIN" >&2
while true; do
  echo "[supervisor] $(date '+%H:%M:%S') minting a host token" >&2
  # `token` reads the key from stdin, which is the one channel that does not show
  # up in `ps` or Win32_Process.CommandLine. Writing it as a flag would leak it to
  # every process on the box.
  JWT=$(printf '%s
' "$KEY" | "$BIN" token "$TUNNEL" --scope host 2>/dev/null | sed -n 's/^Token:[[:space:]]*//p')
  if [ -z "$JWT" ]; then
    echo "[supervisor] $(date '+%H:%M:%S') could not mint a token, retrying in ${RETRY}s" >&2
    sleep "$RETRY"
    continue
  fi
  echo "[supervisor] $(date '+%H:%M:%S') starting with token (${#JWT} bytes)" >&2
  "$BIN" host "$TUNNEL" --token "$JWT" --ports "$PORT"
  status=$?
  echo "[supervisor] $(date '+%H:%M:%S') exited with $status, retrying in ${RETRY}s" >&2
  sleep "$RETRY"
done
