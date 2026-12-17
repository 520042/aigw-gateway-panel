"""One-off importer: main project accounts -> this gateway, without printing secrets.

Reads aigw2's accounts.json directly and POSTs each credential to the running
gateway's admin API over loopback. Secret material never touches a repository
file, a log line, or the tool output: only counts and platform names are shown.
"""
import io
import json
import urllib.request
import urllib.error

MAIN = "C:/Users/liang.zhao/AppData/Local/aigw2/data/accounts.json"
BASE = "http://127.0.0.1:18815/api/v1"
ADMIN = "1ee2fd8dbffe3659a7b4647bb97ba43d4897bf76a8def172aa591463fe95c101"
HEADERS = {"x-gateway-admin": ADMIN, "host": "localhost", "content-type": "application/json"}


def api(path, method="GET", payload=None):
    data = json.dumps(payload).encode() if payload is not None else None
    req = urllib.request.Request(BASE + path, data=data, headers=HEADERS, method=method)
    try:
        with urllib.request.urlopen(req, timeout=30) as response:
            raw = response.read()
            return response.status, (json.loads(raw) if raw else None)
    except urllib.error.HTTPError as error:
        raw = error.read()
        return error.code, (json.loads(raw) if raw else None)


def main():
    source = json.load(io.open(MAIN, encoding="utf-8", errors="ignore"))
    _, existing = api("/subscriptions")
    old = existing if isinstance(existing, list) else (existing or {}).get("accounts") or []
    # The name is what the operator sees; platform+name is the dedupe key. Existing
    # accounts are never deleted or overwritten — only missing ones are imported.
    have = {(a.get("platform"), a.get("name")) for a in old}
    imported = []
    skipped = []
    failed = []
    for account in source:
        platform = account.get("platform")
        name = account.get("name") or platform
        secret = account.get("secret")
        if not platform or not isinstance(secret, str) or not secret.strip():
            skipped.append((platform, "no usable secret"))
            continue
        if (platform, name) in have:
            skipped.append((platform, "already present"))
            continue
        payload = {
            "platform": platform,
            "name": name,
            "allow_private": False,
            "credential": {"kind": "static_token", "token": secret},
        }
        status, result = api("/subscriptions", "POST", payload)
        if status in (200, 201):
            imported.append(platform)
            have.add((platform, name))
        else:
            code = ((result or {}).get("error") or {}).get("code") if isinstance(result, dict) else None
            failed.append((platform, status, code))
    print("source accounts:", len(source))
    print("imported:", len(imported), imported)
    print("skipped:", len(skipped), skipped)
    print("failed:", len(failed), failed)
    _, after = api("/subscriptions")
    rows = after if isinstance(after, list) else (after or {}).get("accounts") or []
    print("total accounts now:", len(rows))


if __name__ == "__main__":
    main()
