"""One-off: create sources for the imported main-project accounts and bind them.

Uses only public fields from the main project's provider manifests (base URL,
model list, name) and account *ids* from the local gateway API. No secret value
is read from accounts.json or printed anywhere.
"""
import io
import json
import re
import urllib.request
import urllib.error

ADMIN = "1ee2fd8dbffe3659a7b4647bb97ba43d4897bf76a8def172aa591463fe95c101"
BASE = "http://127.0.0.1:18815/api/v1"
HEADERS = {"x-gateway-admin": ADMIN, "host": "localhost", "content-type": "application/json"}
MAIN_PROVIDERS = "C:/Users/liang.zhao/Downloads/网关项目/aigw2/providers"
REC_PROVIDERS = "examples/providers"
PLATFORMS = ["apk-doubao", "apk-wps", "wb-gateway", "anon-zen", "kilo",
             "web-deepseek", "apk-yuanbao", "apk-raccoon", "apk-orcaterm", "apk-qoder"]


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


def manifest_value(text, key):
    match = re.search(rf'^{key}\s*=\s*"([^"]*)"', text, re.M)
    return match.group(1) if match else ""


def main():
    _, accounts = api("/subscriptions")
    accounts = accounts if isinstance(accounts, list) else (accounts or {}).get("accounts") or []
    _, sources = api("/sources")
    sources = sources if isinstance(sources, list) else (sources or {}).get("sources") or []
    existing = {s.get("provider_id") for s in sources if s.get("provider_id")}

    created, bound, skipped = [], [], []
    for platform in PLATFORMS:
        if platform in existing:
            skipped.append((platform, "source already exists"))
            continue
        main_toml = f"{MAIN_PROVIDERS}/{platform}.toml"
        rec_toml = f"{REC_PROVIDERS}/{platform}/provider.toml"
        try:
            main_text = io.open(main_toml, encoding="utf-8", errors="ignore").read()
            rec_text = io.open(rec_toml, encoding="utf-8", errors="ignore").read()
        except OSError as error:
            skipped.append((platform, f"manifest missing: {error}"))
            continue
        base_url = manifest_value(main_text, "base_url")
        plugin_id = manifest_value(rec_text, "plugin_id") or "openai-compatible"
        name_match = re.search(r'^name\s*=\s*\{[^}]*default\s*=\s*"([^"]+)"', rec_text, re.M)
        name = name_match.group(1) if name_match else platform
        # Creation validates model ids against the plugin's model_policy, not the
        # provider manifest. Read it line by line: the policy block is multiline and
        # a regex across the whole file matched nothing.
        models = []
        try:
            plugin_text = io.open(f"examples/plugins/{plugin_id}/plugin.toml", encoding="utf-8").read()
            lines = plugin_text.splitlines()
            in_policy = False
            policy_lines = []
            for line in lines:
                if line.strip() == "[model_policy]":
                    in_policy = True
                    continue
                if in_policy and line.startswith("["):
                    break
                if in_policy:
                    policy_lines.append(line)
            policy_text = "\n".join(policy_lines)
            allow_custom = "allow_custom = true" in policy_text
            models = re.findall(r'"([^"]+)"', policy_text)
            if not models and allow_custom:
                mm = re.search(r'models\s*=\s*\[(.*?)\]', rec_text, re.S)
                models = re.findall(r'"([^"]+)"', mm.group(1)) if mm else []
        except OSError:
            mm = re.search(r'models\s*=\s*\[(.*?)\]', rec_text, re.S)
            models = re.findall(r'"([^"]+)"', mm.group(1)) if mm else []
        if not base_url:
            skipped.append((platform, "no base_url"))
            continue
        status, source = api("/sources", "POST", {
            "name": name,
            "base_url": base_url,
            # Account-backed sources need no source-level secret: the credential
            # comes from the bound subscription account.
            "auth_kind": "none",
            "plugin_id": plugin_id,
            "provider_id": platform,
            "enabled": True,
            "allow_private": False,
            "models": models,
        })
        if status not in (200, 201):
            skipped.append((platform, f"create {status} {source}"))
            continue
        created.append((platform, len(models), source.get("id")))
        ids = [a["id"] for a in accounts if a.get("platform") == platform]
        if ids:
            status, _ = api(f"/sources/{source['id']}/subscription", "PUT", {"account_ids": ids[:20]})
            if status == 200:
                bound.append((platform, len(ids)))
            else:
                skipped.append((platform, f"bind {status}"))
    print("created:", len(created), created)
    print("bound:", len(bound), bound)
    print("skipped:", len(skipped), skipped)
    _, after_sources = api("/sources")
    after_sources = after_sources if isinstance(after_sources, list) else (after_sources or {}).get("sources") or []
    _, after_accounts = api("/subscriptions")
    after_accounts = after_accounts if isinstance(after_accounts, list) else (after_accounts or {}).get("accounts") or []
    print("sources now:", len(after_sources), "| linked accounts:",
          sum(1 for a in after_accounts if a.get("linked_sources")))


if __name__ == "__main__":
    main()
