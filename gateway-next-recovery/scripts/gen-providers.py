"""Generate the representative provider manifests from the reference catalogue.

Every base_url, name and model list is read from ../aigw2/providers/<id>.toml.
Nothing here is invented: a wrong destination would be a wrong destination at
runtime, and the whole point of moving onboarding into a catalogue is that the
address is a fact the project already knows.
"""
import os
import tomllib

REF = os.path.join('..', 'aigw2', 'providers')


def ref(pid, key):
    with open(os.path.join(REF, '%s.toml' % pid), 'rb') as handle:
        return tomllib.load(handle).get(key)


def toml_string(value):
    escaped = value.replace('\\', '\\\\').replace('"', '\\"')
    return '"%s"' % escaped


# id, reference id, group, login, plugin_id
ENTRIES = [
    ('api-deepseek', 'api-deepseek', 'official', 'manual', 'openai-compatible'),
    ('api-gemini', 'api-gemini', 'official', 'manual', 'gemini-aistudio'),
    ('api-openrouter', 'api-openrouter', 'official', 'manual', 'openai-compatible'),
    ('sub-codex', 'sub-codex', 'sub', 'oauth', 'codex'),
    ('sub-claude', 'sub-claude', 'sub', 'oauth', 'openai-compatible'),
    ('sub-kiro', 'sub-kiro', 'sub', 'manual', 'kiro'),
    ('wb-gateway', 'wb-gateway', 'client', 'device', 'wb-gateway'),
    ('wb-gateway-intl', 'wb-gateway-intl', 'client', 'device', 'wb-gateway-intl'),
    ('cline', 'cline', 'client', 'device', 'cline'),
    # Not `qr`: the gateway cannot drive 豆包's scan. The operator scans with the
    # phone app and then pastes the resulting Cookie, which is `manual`. This row
    # was missed when the automatic `qr_scan -> manual` mapping was fixed, so
    # regenerating reintroduced a `qr` entry with no `login_params` — a button that
    # fails with LOGIN_FLOW_UNSUPPORTED on click, and a manifest the loader now
    # rejects outright.
    ('apk-doubao', 'apk-doubao', 'client', 'manual', 'doubao'),
    ('web-qwen', 'web-qwen', 'client', 'manual', 'web-qwen'),
    ('web-trae', 'web-trae', 'client', 'manual', 'trae'),
    ('apk-qoder', 'apk-qoder', 'client', 'device', 'qoder'),
    ('minimax', 'minimax', 'client', 'device', 'monkeycode'),
    ('kilo', 'kilo', 'free', 'none', 'kilo-gateway'),
    ('pollinations', 'pollinations', 'free', 'none', 'pollinations'),
    ('anon-ovh', 'anon-ovh', 'free', 'none', 'ovh-anon'),
]

# Login parameters for the driven flows, taken from the reference project's own
# connector code. Only shapes the reference actually records are stated here.
LOGIN_PARAMS = {
    'sub-codex': [
        'client_id = "app_EMoamEEZ73f0CkXaXp7hrann"',
        'scopes = "openid profile email offline_access"',
        'authorize_endpoint = "https://auth.openai.com/oauth/authorize"',
        'token_endpoint = "https://auth.openai.com/oauth/token"',
    ],
    'sub-claude': [
        'client_id = "9d1c250a-e61b-44d9-88ed-5944d1962f5e"',
        'scopes = "user:inference user:profile"',
        'authorize_endpoint = "https://claude.ai/oauth/authorize"',
        'token_endpoint = "https://console.anthropic.com/v1/oauth/token"',
    ],
    'wb-gateway': [
        'token_endpoint = "https://copilot.tencent.com/v2/plugin/auth/token"',
        'device_authorization_endpoint = "https://copilot.tencent.com/v2/plugin/auth/state"',
        'pending = "status200"',
        'poll_headers = [',
        '  "X-No-Authorization",',
        '  "X-No-User-Id",',
        '  "X-No-Enterprise-Id",',
        '  "X-No-Department-Info",',
        ']',
    ],
    'wb-gateway-intl': [
        'token_endpoint = "https://copilot.tencent.com/v2/plugin/auth/token"',
        'device_authorization_endpoint = "https://copilot.tencent.com/v2/plugin/auth/state"',
        'pending = "status200"',
        'poll_headers = [',
        '  "X-No-Authorization",',
        '  "X-No-User-Id",',
        '  "X-No-Enterprise-Id",',
        '  "X-No-Department-Info",',
        ']',
    ],
    'cline': [
        'client_id = "workos-client-id"',
        'device_authorization_endpoint = "https://api.cline.bot/api/v1/user_management/device_authorization"',
        'token_endpoint = "https://api.cline.bot/api/v1/user_management/authenticate"',
        'pending = "status200"',
    ],
    # Qoder answers 404 to mean "keep waiting" — a generic poller treats that as
    # failure, which is why it is declared rather than inferred.
    'apk-qoder': [
        'device_authorization_endpoint = "https://api1.qoder.sh/api/v1/deviceToken/create"',
        'token_endpoint = "https://api1.qoder.sh/api/v1/deviceToken/poll"',
        'pending = "status404"',
    ],
    # MiniMax answers 400 + authorization_pending, the opposite of Cline.
    'minimax': [
        'device_authorization_endpoint = "https://agent.minimax.cn/v1/device/authorize"',
        'token_endpoint = "https://agent.minimax.cn/v1/device/token"',
        'pending = "status400_pending"',
    ],
}




# ---------------------------------------------------------------------------
# Bulk migration of the reference catalogue.
#
# The representative set above is hand-curated because each entry exercises a
# distinct login variant. The rest of the catalogue is mechanical: an `api-*`
# source is an official key used directly, and its address, name and models are
# already recorded in the reference project. Migrating them is what makes the
# catalogue worth having — 17 platforms is a demo, 159 is a directory.
#
# Classification is by prefix plus an explicit override map, because a prefix is a
# file naming habit and not a contract (the reference project's own comment says
# the same thing). A source whose class cannot be decided is skipped, never
# guessed: a wrong group sends the operator to the wrong login flow.

# Prefix -> group, applied only when no override matches.
PREFIX_GROUPS = [
    ('api-', 'official'),
    ('sub-', 'sub'),
    ('apk-', 'client'),
    ('web-', 'client'),
    ('wb-', 'client'),
    ('free-', 'free'),
    ('anon-', 'free'),
]

# The `free-` prefix covers two different things, and the difference is what the
# operator has to do, not a matter of taste:
#
#   * a charity relay (公益站) issues a key, but the key is not from the vendor and
#     the service promises nothing — the operator pastes a credential;
#   * a free lane (anon lane, keyless pool) has no credential at all.
#
# Filing them together made "free" mean both "paste a key" and "paste nothing",
# so the group could not be used to decide anything. Classification is by the
# name the reference project gave it: every charity entry carries 公益 or 福利.
CHARITY_MARKERS = ('公益', '福利')
FREE_LANE_IDS = {'anon-ovh', 'anon-zen', 'kilo', 'pollinations'}


def _refine_free(pid, name, group):
    """Split the `free-` prefix into charity relays and credential-free lanes."""
    if group != 'free':
        return group
    if pid in FREE_LANE_IDS:
        return 'free'
    if any(marker in (name or '') for marker in CHARITY_MARKERS):
        return 'charity'
    # No marker and not a known keyless lane: leave it as `free` rather than
    # guessing. A charity relay misfiled as a free lane shows the wrong form
    # (no credential field), which fails at the first call.
    return group

# Sources whose prefix lies about them, decided by hand.
GROUP_OVERRIDE = {
    'cline': 'client',
    'codearts': 'official',
    'codex': 'official',
    'joycode': 'client',
    'kilo': 'free',
    'kimi-code': 'official',
    'lobster': 'client',
    'mimo': 'client',
    'minimax': 'official',
    'pollinations': 'free',
    'search1api': 'official',
}

# auth value -> login kind, when the reference project already knows how.
# The reference project's `auth` says how the *operator* obtains a credential, not
# what the gateway can drive. `qr_scan` is the clearest case: the operator scans
# with their phone, then copies the resulting Cookie out of DevTools — so the
# gateway cannot obtain it and the platform is `manual`. Mapping it to `qr` invented
# three platforms the gateway could "scan" for, and each answered
# LOGIN_FLOW_UNSUPPORTED the moment it was clicked.
AUTH_LOGIN = {
    'anon': 'none',
    'api_key': 'manual',
    'cookie': 'manual',
    'qr_scan': 'manual',
    'o_auth_device': 'manual',
}

# The plugin that serves a provider, by the reference project's `upstream_kind`.
# Anything without a private protocol is a plain OpenAI-compatible endpoint.
KIND_PLUGIN = {
    'accio': 'accio',
    'autoclaw': 'autoclaw',
    'chatglm': 'web-glm',
    'cloudcode': 'cloudcode',
    'coze': 'coze',
    'commandcode': 'commandcode',
    'deepseek-web': 'deepseek',
    'devin': 'devin',
    'doubao': 'doubao',
    'joycode': 'joycode',
    'kiro': 'kiro',
    'kuku': 'kuku',
    'metaso': 'metaso',
    'mimo': 'mimo',
    'monkeycode': 'monkeycode',
    'opencode': 'opencode',
    'orcaterm': 'orcaterm',
    'qoder': 'qoder',
    'qwen-web': 'web-qwen',
    'trae': 'trae',
    'yuanbao': 'yuanbao',
}


def bulk_entries():
    """Every reference provider that can be classified without guessing."""
    import glob

    out = []
    for path in sorted(glob.glob(os.path.join(REF, '*.toml'))):
        with open(path, 'rb') as handle:
            data = tomllib.load(handle)
        pid = data.get('id')
        if not pid:
            continue
        base = data.get('base_url')
        if not base:
            # No destination means nothing to add. Skipping is honest; inventing
            # one would be a wrong address at runtime.
            continue
        if base.startswith('@'):
            # A placeholder like `@officeace_base_url` means the reference project
            # expects the operator to supply it. Writing it through would create a
            # catalogue row whose address is a variable name, so the entry is left
            # out until a real endpoint is known.
            continue
        group = GROUP_OVERRIDE.get(pid)
        if not group:
            for prefix, mapped in PREFIX_GROUPS:
                if pid.startswith(prefix):
                    group = mapped
                    break
        if not group:
            continue
        login = AUTH_LOGIN.get(data.get('auth'))
        if not login:
            continue
        kind = data.get('upstream_kind')
        plugin = KIND_PLUGIN.get(kind, 'openai-compatible')
        if plugin == 'openai-compatible':
            # A private-protocol source with no adapter in this build cannot be
            # added yet; listing it under the passthrough plugin would promise a
            # connection that fails on the first request.
            if kind and kind not in KIND_PLUGIN:
                continue
        name = data.get('name') or pid
        group = _refine_free(pid, name, group)
        out.append({
            'id': pid,
            'name': name,
            'group': group,
            'login': login,
            'base_url': base,
            'login_url': data.get('login_url'),
            'plugin_id': plugin,
            'models': data.get('models') or [],
        })
    return out


def main():
    os.makedirs('examples/providers', exist_ok=True)
    written = []
    for pid, refid, group, login, plugin in ENTRIES:
        base = ref(refid, 'base_url')
        name = ref(refid, 'name') or pid
        login_url = ref(refid, 'login_url')
        models = ref(refid, 'models') or []
        folder = os.path.join('examples', 'providers', pid)
        os.makedirs(folder, exist_ok=True)

        lines = [
            '# base_url, name and models are copied from ../aigw2/providers/%s.toml.' % refid,
            "# `group` and `login` are this repo's classification of that platform.",
            'id = %s' % toml_string(pid),
            'name = { default = %s }' % toml_string(name),
            'group = "%s"' % group,
            'login = "%s"' % login,
            'base_url = %s' % toml_string(base),
        ]
        if login_url:
            lines.append('login_url = %s' % toml_string(login_url))
        lines.append('plugin_id = %s' % toml_string(plugin))
        # `models` must be emitted BEFORE the `[login_params]` table: in TOML a
        # bare key after a table header belongs to that table, so a later `models`
        # silently becomes `login_params.models` and the top-level field vanishes.
        if models:
            lines.append('')
            lines.append('models = [')
            for model in models[:40]:
                lines.append('  %s,' % toml_string(model))
            lines.append(']')
        params = LOGIN_PARAMS.get(pid)
        if params:
            lines.append('')
            lines.append('[login_params]')
            lines.extend(params)
        path = os.path.join(folder, 'provider.toml')
        with open(path, 'w', encoding='utf-8', newline='\n') as handle:
            handle.write(chr(10).join(lines) + chr(10))
        written.append(pid)

    # Then the bulk migration. A representative entry wins: its hand-checked login
    # parameters are what make the flow actually runnable.
    bulk = {row['id']: row for row in bulk_entries()}
    for pid in written:
        bulk.pop(pid, None)
    for pid, row in sorted(bulk.items()):
        folder = os.path.join('examples', 'providers', pid)
        os.makedirs(folder, exist_ok=True)
        lines = [
            '# Migrated from ../aigw2/providers/%s.toml. base_url, name and models are' % pid,
            '# copied from it; `group` and `login` are this repo classification.',
            'id = %s' % toml_string(pid),
            'name = { default = %s }' % toml_string(row['name']),
            'group = "%s"' % row['group'],
            'login = "%s"' % row['login'],
            'base_url = %s' % toml_string(row['base_url']),
        ]
        if row['login_url']:
            lines.append('login_url = %s' % toml_string(row['login_url']))
        lines.append('plugin_id = %s' % toml_string(row['plugin_id']))
        if row['models']:
            lines.append('')
            lines.append('models = [')
            for model in row['models'][:40]:
                lines.append('  %s,' % toml_string(model))
            lines.append(']')
        path = os.path.join(folder, 'provider.toml')
        with open(path, 'w', encoding='utf-8', newline=chr(10)) as handle:
            handle.write(chr(10).join(lines) + chr(10))
        written.append(pid)

    print('written:', len(written))
    print('  representative: %d' % (len(written) - len(bulk)))
    print('  migrated:       %d' % len(bulk))


if __name__ == '__main__':
    main()
