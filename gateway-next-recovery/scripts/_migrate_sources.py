"""One-shot codemod: legacy `POST /api/v1/sources` fixtures -> Provider connections.

Why a file instead of a shell heredoc: this host's shell layer rewrites
backslash escapes inside heredocs, so `\\s` / `\\n` reached Python as `/s` / `/n`
and every pattern silently matched nothing. Writing the script to disk keeps the
regular expressions intact.

Scope: only scripts whose sole legacy call is the create (`api('/sources', 'POST', {`).
Scripts that also PUT/DELETE/sync a source are left for a manual pass.
"""
import io
import re
import sys
import glob

NEEDLE = "api('/sources', 'POST', {"


def patch(text, apply_changes=True):
    out = []
    i = 0
    count = 0
    while True:
        j = text.find(NEEDLE, i)
        if j < 0:
            out.append(text[i:])
            break
        out.append(text[i:j])
        k = j + len(NEEDLE)
        depth = 1
        while depth > 0:
            ch = text[k]
            if ch == '{':
                depth += 1
            elif ch == '}':
                depth -= 1
            k += 1
        body = text[j + len(NEEDLE):k - 1]
        has_plugin = re.search(r"^\s*plugin_id:", body, re.M) is not None
        # `name:` is the source field; the connection calls it display_name.
        body = re.sub(r"^(\s*)name:", r"\1display_name:", body, flags=re.M)
        # plugin_id doubles as the implementation id and the provider id.
        body = re.sub(r"plugin_id:\s*([^,\n]+?),(\s|$)",
                      lambda m: "provider_id: %s, implementation_id: %s,%s" % (m.group(1), m.group(1), m.group(2)),
                      body)
        body = body.replace("auth_kind: 'bearer'", "auth_kind: 'api_key'")
        lead = re.match(r"\n(\s*)", body)
        indent = lead.group(1) if lead else '    '
        extra = "\n%simplementation_kind: 'first_party',\n%scapabilities: ['chat', 'stream', 'models', 'tools']," % (indent, indent)
        if not has_plugin:
            extra += "\n%sprovider_id: 'local-fixture',\n%simplementation_id: 'openai-compatible'," % (indent, indent)
        body = extra + body
        out.append("api('/provider-connections', 'POST', {" + body + "}")
        count += 1
        i = k
    result = ''.join(out)
    return result, count


def main():
    targets = []
    for path in sorted(glob.glob('scripts/*.mjs')):
        text = io.open(path, encoding='utf-8').read()
        if NEEDLE not in text:
            continue
        if re.search(r"api\(`/sources/|'/sources/", text):
            continue  # has other legacy calls: manual pass
        targets.append(path)
    changed = 0
    for path in targets:
        text = io.open(path, encoding='utf-8').read()
        new, count = patch(text)
        if new != text:
            io.open(path, 'w', encoding='utf-8', newline='').write(new)
            changed += 1
            print('patched %-52s calls=%d' % (path, count))
    print('files=%d changed=%d' % (len(targets), changed))


if __name__ == '__main__':
    main()
