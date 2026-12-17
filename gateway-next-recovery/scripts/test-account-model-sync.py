"""Exercise the real model-sync endpoint for every source that has an account bound.

Reports, per source: how many models the platform actually returned, or the exact
error. This is the "test the logged-in accounts' model fetch" step: a source whose
credential is dead shows up here as a refusal rather than as an empty list nobody
notices.
"""
import json
import urllib.error
import urllib.request

ADMIN = "1ee2fd8dbffe3659a7b4647bb97ba43d4897bf76a8def172aa591463fe95c101"
BASE = "http://127.0.0.1:18815/api/v1"
HEAD = {"x-gateway-admin": ADMIN, "host": "localhost", "content-type": "application/json"}


def call(path, method="GET", payload=None, timeout=90):
    data = json.dumps(payload).encode() if payload is not None else None
    request = urllib.request.Request(BASE + path, data=data, headers=HEAD, method=method)
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            raw = response.read()
            return response.status, (json.loads(raw) if raw else None)
    except urllib.error.HTTPError as error:
        raw = error.read()
        return error.code, (json.loads(raw) if raw else None)
    except Exception as error:  # timeouts, resets
        return 0, {"error": {"code": type(error).__name__}}


def main():
    _, sources = call("/sources")
    rows = sources if isinstance(sources, list) else (sources or {}).get("sources") or []
    _, subs = call("/subscriptions")
    accounts = subs if isinstance(subs, list) else (subs or {}).get("accounts") or []
    bound = {source_id: 0 for source in rows for source_id in []}
    for account in accounts:
        for source_id in account.get("linked_source_ids") or []:
            bound[source_id] = bound.get(source_id, 0) + 1

    print(f"{'source':26} {'accounts':>8} {'enabled':>7}  before -> after  result")
    ok = failed = skipped = 0
    for source in rows:
        if source.get("is_demo"):
            continue
        sid = source["id"]
        before = len(source.get("models") or [])
        count = bound.get(sid, 0)
        if not source.get("enabled"):
            print(f"{source['name'][:26]:26} {count:>8} {'no':>7}  {before:>6}          skipped: disabled")
            skipped += 1
            continue
        if not count:
            print(f"{source['name'][:26]:26} {count:>8} {'yes':>7}  {before:>6}          skipped: no account")
            skipped += 1
            continue
        status, result = call(f"/sources/{sid}/sync", "POST", {})
        if status in (200, 201) and isinstance(result, dict):
            after = len(result.get("models") or [])
            print(f"{source['name'][:26]:26} {count:>8} {'yes':>7}  {before:>6} -> {after:<6} ok")
            ok += 1
        else:
            code = ((result or {}).get("error") or {}).get("code") if isinstance(result, dict) else result
            print(f"{source['name'][:26]:26} {count:>8} {'yes':>7}  {before:>6}          FAILED {status} {code}")
            failed += 1
    print(f"\nok={ok} failed={failed} skipped={skipped}")


if __name__ == "__main__":
    main()
