// @vitest-environment jsdom
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { PluginsPage } from '../src/pages/Plugins';
import { SourceCard } from '../src/pages/sources/SourceCard';
import { SourceForm } from '../src/pages/sources/SourceForm';
import { api } from '../src/lib/api';
import type { Plugin, PluginField, PluginList, Source } from '../src/lib/types';
import { authKindFor, defaultBaseUrl, fieldBinding, fixedModels, pluginCategory, pluginFields, pluginSchemaSupported, validatePluginFields } from '../src/lib/pluginFields';
import { translate } from '../src/i18n';

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function () { this.setAttribute('open', ''); };
  HTMLDialogElement.prototype.close = function () { this.removeAttribute('open'); };
});
beforeEach(() => {
  vi.spyOn(api, 'verification').mockResolvedValue({ settings: { enabled: false, models: [] }, revision: 1, checks: [], batches: [], automatic_attempts_today: 0, daily_limit: 20 });
  const values = new Map<string, string>();
  const storage = { getItem: (key: string) => values.get(key) ?? null, setItem: (key: string, value: string) => values.set(key, value), removeItem: (key: string) => values.delete(key), clear: () => values.clear() };
  Object.defineProperty(window, 'localStorage', { configurable: true, value: storage });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

function plugin(overrides: Partial<Plugin> = {}): Plugin {
  return {
    id: 'openai-compatible', version: '1.0.0', api_version: 1, name: 'OpenAI compatible',
    description: 'Forwards canonical text chat.', adapter_kind: 'openai_compatible',
    chat: true, embeddings: false, streaming: true, tool_calling: true, vision: false,
    built_in: true, manifest: null, ...overrides,
  };
}
const source: Source = {
  id: 'one', name: 'Alpha API', base_url: 'https://alpha.example/v1', auth_kind: 'none',
  plugin_id: 'openai-compatible', enabled: true, allow_private: false, is_demo: false,
  models: ['model-a'], has_secret: false, status: 'untested', last_error: null, updated_at: 0,
};
function mount(ui: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return { ...render(<QueryClientProvider client={client}><PreferencesProvider>{ui}</PreferencesProvider></QueryClientProvider>), client };
}

describe('plugin catalog page', () => {
  it('shows declared capabilities and marks unimplemented transports as unsupported', async () => {
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [plugin()], skipped: [] });
    mount(<PluginsPage />);
    await screen.findByRole('heading', { name: 'OpenAI compatible' });
    const card = screen.getByTestId('plugin-openai-compatible');
    // Chat and streaming are claimed; embeddings and vision are not, and saying so
    // is the correct state rather than a failure.
    expect(card.textContent).toContain('对话');
    expect(card.textContent).toContain('流式');
    expect(card.textContent).toContain('不支持');
    expect(card.textContent).toContain('内置');
    expect(card.textContent).toContain('v1');
  });

  it('lists skipped manifests by file and stable code without echoing contents', async () => {
    const list: PluginList = {
      plugins: [plugin()],
      skipped: [
        { manifest: 'plugin.toml', code: 'manifest_invalid_toml' },
        { manifest: 'plugin.toml', code: 'manifest_api_version_unsupported' },
      ],
    };
    vi.spyOn(api, 'plugins').mockResolvedValue(list);
    mount(<PluginsPage />);
    await waitFor(() => expect(screen.getByText('2 个清单被跳过')).toBeTruthy());
    expect(screen.getByText('插件清单不是有效的 TOML。')).toBeTruthy();
    expect(screen.getByText('插件契约版本与当前网关不兼容。')).toBeTruthy();
  });

  it('states plainly when no plugin is registered', async () => {
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [], skipped: [] });
    mount(<PluginsPage />);
    expect(await screen.findByText('没有注册任何插件。')).toBeTruthy();
  });
});

describe('source plugin binding', () => {
  it('names the bound adapter on the source card', async () => {
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [plugin()], skipped: [] });
    mount(<SourceCard source={source} onEdit={vi.fn()} />);
    expect(screen.getByTestId('source-plugin-one').textContent).toBe('openai-compatible');
    // The built-in plugin is registered, so nothing is flagged.
    await waitFor(() => expect(screen.queryByTestId('source-plugin-missing-one')).toBeNull());
  });

  it('flags a source whose adapter is no longer registered', async () => {
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [plugin()], skipped: [] });
    mount(<SourceCard source={{ ...source, plugin_id: 'removed-adapter' }} onEdit={vi.fn()} />);
    // The request would fail with 503, so the card must not stay silent.
    expect(await screen.findByTestId('source-plugin-missing-one')).toBeTruthy();
    expect(screen.getByText('此上游绑定的适配插件当前不可用，网关不会改用其他适配器。')).toBeTruthy();
  });

  it('offers only chat-capable adapters and sends the selected one', async () => {
    vi.spyOn(api, 'plugins').mockResolvedValue({
      plugins: [
        plugin(),
        plugin({ id: 'other-adapter', name: 'Other adapter', built_in: false, manifest: 'plugin.toml' }),
        plugin({ id: 'vectors-only', name: 'Vectors only', chat: false, streaming: false }),
      ],
      skipped: [],
    });
    const save = vi.spyOn(api, 'saveSource').mockResolvedValue({ ...source, plugin_id: 'other-adapter' });
    mount(<SourceForm onClose={vi.fn()} onSaved={vi.fn()} />);
    const select = await screen.findByTestId('source-plugin') as HTMLSelectElement;
    await waitFor(() => expect(select.value).toBe('openai-compatible'));
    const values = Array.from(select.options).map(option => option.value);
    expect(values).toContain('other-adapter');
    // A plugin that cannot chat would be a dead end, so it is not offered.
    expect(values).not.toContain('vectors-only');
    fireEvent.change(select, { target: { value: 'other-adapter' } });
    fireEvent.change(screen.getByTestId('source-name'), { target: { value: 'Bound' } });
    // This adapter declares a required secret, and the form now derives
    // `auth_kind` from that; supply it rather than toggling a selector.
    fireEvent.change(screen.getByTestId('source-secret'), { target: { value: 'other-credential' } });
    fireEvent.change(screen.getByTestId('source-url'), { target: { value: 'https://alpha.example/v1' } });
    fireEvent.change(screen.getByTestId('source-models'), { target: { value: 'model-a' } });
    fireEvent.submit(screen.getByTestId('source-form'));
    await waitFor(() => expect(save).toHaveBeenCalled());
    expect(save.mock.calls[0][0]).toMatchObject({ plugin_id: 'other-adapter' });
  });

  it('warns that changing the adapter invalidates existing verification', async () => {
    vi.spyOn(api, 'plugins').mockResolvedValue({
      plugins: [plugin(), plugin({ id: 'other-adapter', name: 'Other adapter', built_in: false })],
      skipped: [],
    });
    mount(<SourceForm source={source} onClose={vi.fn()} onSaved={vi.fn()} />);
    const select = await screen.findByTestId('source-plugin');
    await waitFor(() => expect((select as HTMLSelectElement).value).toBe('openai-compatible'));
    expect(screen.queryByText('更换适配插件会让已有的模型验证结果失效，需要重新验证。')).toBeNull();
    fireEvent.change(select, { target: { value: 'other-adapter' } });
    expect(screen.getByText('更换适配插件会让已有的模型验证结果失效，需要重新验证。')).toBeTruthy();
  });

  it('keeps the current binding and warns when the catalog cannot be read', async () => {
    vi.spyOn(api, 'plugins').mockRejectedValue(new Error('offline'));
    mount(<SourceForm source={source} onClose={vi.fn()} onSaved={vi.fn()} />);
    expect(await screen.findByText('插件列表暂时读取失败，成功加载前禁止保存，请刷新重试。')).toBeTruthy();
    expect((screen.getByTestId('source-save') as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId('source-plugin') as HTMLSelectElement).value).toBe('openai-compatible');
  });

  it('defaults a new source to the built-in adapter regardless of manifest order', async () => {
    // Manifests sort before the built-in id; the default must not follow that.
    vi.spyOn(api, 'plugins').mockResolvedValue({
      plugins: [
        plugin({ id: 'aaa-external', name: 'Aaa external', built_in: false, manifest: 'plugin.toml' }),
        plugin(),
      ],
      skipped: [],
    });
    const save = vi.spyOn(api, 'saveSource').mockResolvedValue(source);
    mount(<SourceForm onClose={vi.fn()} onSaved={vi.fn()} />);
    const select = await screen.findByTestId('source-plugin') as HTMLSelectElement;
    await waitFor(() => expect(select.value).toBe('openai-compatible'));
    fireEvent.change(screen.getByTestId('source-name'), { target: { value: 'New' } });
    fireEvent.change(screen.getByTestId('source-url'), { target: { value: 'https://alpha.example/v1' } });
    fireEvent.submit(screen.getByTestId('source-form'));
    await waitFor(() => expect(save).toHaveBeenCalled());
    expect(save.mock.calls[0][0]).toMatchObject({ plugin_id: 'openai-compatible' });
  });
});

function schemaPlugin(overrides: Partial<Plugin> = {}): Plugin {
  return plugin({
    name_i18n: { default: 'Profile adapter', translations: { 'zh-CN': '协议适配器' } },
    description_i18n: { default: 'Profile description', translations: { 'zh-CN': '本地化协议说明' } },
    source_schema: { fields: [
      { id: 'endpoint', binding: 'base_url', label: { default: 'Endpoint', translations: { 'zh-CN': '服务端点' } }, kind: 'url', required: true, sensitive: false },
      { id: 'private', binding: 'allow_private', label: { default: 'Private routing' }, kind: 'boolean', required: true, sensitive: false },
    ] },
    auth_schema: { fields: [{ id: 'credential', binding: 'secret', label: { default: 'Credential', translations: { 'zh-CN': '协议凭据' } }, kind: 'secret', sensitive: true, required: true }] },
    protocol_profile: { chat_path: 'messages', models_path: 'catalog', auth_placement: 'header', auth_header: 'x-api-key' },
    runnable: true, unavailable_reason: null, ...overrides,
  });
}
function fillDraft() {
  fireEvent.change(screen.getByTestId('source-name'), { target: { value: 'Unsaved private name' } });
  fireEvent.change(screen.getByTestId('source-url'), { target: { value: 'https://upstream.example/v2' } });
  fireEvent.change(screen.getByTestId('source-models'), { target: { value: 'my-model' } });
}

describe('bounded dynamic plugin fields', () => {
  it('renders localized source/auth fields and profile hints, masks secret and preserves drafts on preferences changes', async () => {
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [schemaPlugin()], skipped: [] });
    const save = vi.spyOn(api, 'saveSource').mockResolvedValue(source);
    const storage = vi.spyOn(window.localStorage, 'setItem');
    const session = vi.spyOn(window.sessionStorage, 'setItem');
    const { client } = mount(<SourceForm onClose={vi.fn()} onSaved={vi.fn()} />);
    await screen.findByText('协议适配器 · openai-compatible');
    expect(screen.getByLabelText('服务端点 · 必填')).toBeTruthy();
    expect(screen.getByLabelText('协议凭据 · 必填')).toBeTruthy();
    // The private-network opt-in is real but no longer sits among the connection
    // fields: it lives behind the advanced disclosure, so it is present in the
    // DOM yet not a field the operator trips over while onboarding a source.
    expect(screen.getByTestId('source-private')).toBeTruthy();
    expect(screen.getByText('高级选项')).toBeTruthy();
    expect(screen.getByText(/通过 x-api-key 发送/)).toBeTruthy();
    fillDraft();
    const secret = screen.getByTestId('source-secret') as HTMLInputElement;
    expect(secret.type).toBe('password');
    fireEvent.change(secret, { target: { value: 'private-draft-credential' } });
    expect(storage).not.toHaveBeenCalled(); expect(session).not.toHaveBeenCalled();
    expect(JSON.stringify(client.getQueryCache().getAll().map(query => query.state.data))).not.toContain('private-draft-credential');
    expect(client.getMutationCache().getAll()).toHaveLength(0);
    fireEvent.change(screen.getByTestId('modal-language-select'), { target: { value: 'en' } });
    fireEvent.click(screen.getByTestId('modal-theme-toggle'));
    expect(screen.getByLabelText('Endpoint · Required')).toBeTruthy();
    expect((screen.getByTestId('source-name') as HTMLInputElement).value).toBe('Unsaved private name');
    expect((screen.getByTestId('source-url') as HTMLInputElement).value).toBe('https://upstream.example/v2');
    expect((screen.getByTestId('source-models') as HTMLTextAreaElement).value).toBe('my-model');
    expect(secret.value).toBe('private-draft-credential');
    expect(save).not.toHaveBeenCalled();
  });

  it('validates required credentials before sending and sends only existing host fields', async () => {
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [schemaPlugin()], skipped: [] });
    const save = vi.spyOn(api, 'saveSource').mockResolvedValue(source);
    mount(<SourceForm onClose={vi.fn()} onSaved={vi.fn()} />);
    await screen.findByText('协议适配器 · openai-compatible'); fillDraft();
    fireEvent.submit(screen.getByTestId('source-form'));
    expect(save).not.toHaveBeenCalled();
    expect(screen.getByRole('alert').textContent).toContain('请输入密钥');
    // A required secret is now the *only* thing that decides `auth_kind`, so
    // submitting without one must keep failing; there is no selector to flip.
    fireEvent.submit(screen.getByTestId('source-form')); expect(save).not.toHaveBeenCalled();
    fireEvent.change(screen.getByTestId('source-secret'), { target: { value: 'fresh-credential' } });
    fireEvent.submit(screen.getByTestId('source-form'));
    await waitFor(() => expect(save).toHaveBeenCalledOnce());
    expect(save.mock.calls[0][0]).toMatchObject({ auth_kind: 'bearer', secret: 'fresh-credential', base_url: 'https://upstream.example/v2', allow_private: false });
    // `provider_id` is sent for a new source so the row records which catalogue
    // entry produced it; an edit omits it.
    expect(Object.keys(save.mock.calls[0][0]).sort()).toEqual(['allow_private', 'auth_kind', 'base_url', 'clear_secret', 'enabled', 'models', 'name', 'plugin_id', 'provider_id', 'secret', 'verification'].sort());
  });

  it('retains the stored secret only for the same adapter and clears drafts on every switch', async () => {
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [schemaPlugin(), schemaPlugin({ id: 'alternate', name: 'Alternate' })], skipped: [] });
    const save = vi.spyOn(api, 'saveSource').mockResolvedValue(source);
    mount(<SourceForm source={{ ...source, auth_kind: 'bearer', has_secret: true }} onClose={vi.fn()} onSaved={vi.fn()} />);
    await screen.findByText('协议适配器 · openai-compatible');
    expect((screen.getByTestId('source-secret') as HTMLInputElement).required).toBe(false);
    fireEvent.change(screen.getByTestId('source-secret'), { target: { value: 'old-draft' } });
    fireEvent.change(screen.getByTestId('source-plugin'), { target: { value: 'alternate' } });
    expect((screen.getByTestId('source-secret') as HTMLInputElement).value).toBe('');
    expect((screen.getByTestId('source-secret') as HTMLInputElement).required).toBe(true);
    fireEvent.submit(screen.getByTestId('source-form')); expect(save).not.toHaveBeenCalled();
    fireEvent.change(screen.getByTestId('source-plugin'), { target: { value: source.plugin_id } });
    fireEvent.submit(screen.getByTestId('source-form')); expect(save).not.toHaveBeenCalled();
    fireEvent.change(screen.getByTestId('source-secret'), { target: { value: 'new-draft' } });
    fireEvent.submit(screen.getByTestId('source-form')); await waitFor(() => expect(save).toHaveBeenCalledOnce());
  });

  it('displays a missing current adapter as a disabled option and blocks unsafe submit until a choice is made', async () => {
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [plugin()], skipped: [] });
    const save = vi.spyOn(api, 'saveSource').mockResolvedValue(source);
    mount(<SourceForm source={{ ...source, plugin_id: 'gone' }} onClose={vi.fn()} onSaved={vi.fn()} />);
    const option = await screen.findByRole('option', { name: 'gone · 当前适配器不可用，请选择可用插件' }) as HTMLOptionElement;
    expect(option.disabled).toBe(true);
    expect((screen.getByTestId('source-plugin') as HTMLSelectElement).value).toBe('gone');
    expect((screen.getByTestId('source-save') as HTMLButtonElement).disabled).toBe(true);
    fireEvent.submit(screen.getByTestId('source-form')); expect(save).not.toHaveBeenCalled();
    fireEvent.change(screen.getByTestId('source-plugin'), { target: { value: 'openai-compatible' } });
    fireEvent.submit(screen.getByTestId('source-form')); await waitFor(() => expect(save).toHaveBeenCalledOnce());
  });

  it.each([undefined, { plugins: {}, skipped: [] }, { plugins: [schemaPlugin({ source_schema: { fields: null as unknown as PluginField[] } })], skipped: [] }])('rejects malformed catalog data rather than pretending the list is empty', async payload => {
    vi.spyOn(api, 'plugins').mockResolvedValue(payload as PluginList);
    const save = vi.spyOn(api, 'saveSource').mockResolvedValue(source);
    mount(<SourceForm source={source} onClose={vi.fn()} onSaved={vi.fn()} />);
    await screen.findByText('网关返回了非预期的响应。');
    expect((screen.getByTestId('source-save') as HTMLButtonElement).disabled).toBe(true);
    fireEvent.submit(screen.getByTestId('source-form')); expect(save).not.toHaveBeenCalled();
  });

  it.each([
    { id: 'region', kind: 'text', sensitive: false },
    { id: 'choice', kind: { select: { options: ['a', 'b'] } }, sensitive: false },
    { id: 'second-credential', binding: 'secret', kind: 'secret', sensitive: true },
  ] as Partial<PluginField>[])('disables unsupported dynamic field controls and prevents sending: %j', async extra => {
    const p = schemaPlugin();
    p.source_schema!.fields.push({ label: { default: 'Unsupported setting' }, required: false, ...extra } as PluginField);
    const save = vi.spyOn(api, 'saveSource').mockResolvedValue(source);
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [p], skipped: [] });
    mount(<SourceForm onClose={vi.fn()} onSaved={vi.fn()} />);
    const control = await screen.findByLabelText(/Unsupported setting/) as HTMLInputElement;
    expect(control.disabled).toBe(true);
    expect((screen.getByTestId('source-save') as HTMLButtonElement).disabled).toBe(true);
    fireEvent.submit(screen.getByTestId('source-form')); expect(save).not.toHaveBeenCalled();
  });

  it('keeps runnable status separate from advertised capabilities and shows read-only localized profiles', async () => {
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [schemaPlugin({ runnable: false, unavailable_reason: 'adapter_runtime_unsupported', vision: true })], skipped: [] });
    mount(<PluginsPage />);
    await screen.findByRole('heading', { name: '协议适配器' });
    expect(screen.getByText('本地化协议说明')).toBeTruthy();
    expect(screen.getByText('当前运行时不可用')).toBeTruthy();
    expect(screen.getByText('adapter_runtime_unsupported')).toBeTruthy();
    expect(screen.getByText('messages')).toBeTruthy(); expect(screen.getByText('catalog')).toBeTruthy();
    expect(screen.getByText('header · x-api-key')).toBeTruthy();
    expect(screen.getByRole('heading', { name: '声明的能力' })).toBeTruthy();
    // The page carries a filter box now, so assert the card itself has no input
    // rather than the whole page.
    const card = screen.getByTestId('plugin-openai-compatible');
    expect(card.querySelector('input')).toBeNull();
    expect(screen.getByRole('textbox', { name: '搜索协议名称或适配类型' })).toBeTruthy();
  });
});

describe('host schema safety helpers', () => {
  const t = (key: Parameters<typeof translate>[1]) => translate('en', key);
  it('falls back for old or empty schemas and infers only historic IDs', () => {
    const fields = pluginFields(plugin({ auth_schema: { fields: [] }, source_schema: { fields: [] } }), t);
    expect(fields.map(fieldBinding)).toEqual(['base_url', 'allow_private', 'secret']);
    expect(fieldBinding({ ...fields[2], id: 'token', binding: undefined })).toBeUndefined();
    expect(fieldBinding({ ...fields[2], id: 'api_key', binding: undefined })).toBe('secret');
    expect(validatePluginFields(fields, { base_url: 'https://upstream.example', secret: '', allow_private: false }, 'bearer', true)).toBeNull();
  });
  it.each([
    { id: 'region', kind: 'text', sensitive: false },
    { id: 'choice', kind: { select: { options: ['a', 'b'] } }, sensitive: false },
    { id: 'count', kind: 'number', sensitive: false },
    { id: 'api_key', kind: 'secret', sensitive: false },
    { id: 'base_url', kind: 'text', sensitive: false },
    { id: 'api_key', kind: 'secret', sensitive: true },
  ] as Partial<PluginField>[])('rejects unsupported or duplicate bindings: %j', extra => {
    const p = schemaPlugin();
    const fields = [...pluginFields(p, t), { label: { default: 'Extra' }, required: false, ...extra } as PluginField];
    expect(pluginSchemaSupported(p, fields)).toBe(false);
  });
  it('rejects duplicate IDs, missing destination binding and no-auth required-secret conflicts', () => {
    const p = schemaPlugin(); const fields = pluginFields(p, t);
    expect(pluginSchemaSupported(p, fields.map(field => ({ ...field, id: 'duplicate' })))).toBe(false);
    expect(pluginSchemaSupported(p, fields.filter(field => fieldBinding(field) !== 'base_url'))).toBe(false);
    expect(pluginSchemaSupported({ ...p, protocol_profile: { ...p.protocol_profile!, auth_placement: 'none' } }, fields)).toBe(false);
  });
});

describe('derived authentication kind', () => {
  const t = (key: Parameters<typeof translate>[1]) => translate('en', key);
  const api = () => plugin({ source_schema: { fields: [] }, auth_schema: { fields: [] } });
  it('follows the schema instead of asking the operator', () => {
    // No secret field at all: an anonymous lane attaches nothing.
    const anonymous = plugin({ source_schema: { fields: [] }, auth_schema: { fields: [] } });
    anonymous.auth_schema = { fields: [] };
    const anonymousFields = pluginFields({ ...anonymous, auth_schema: { fields: [{ id: 'api_key', label: { default: 'K' }, kind: 'secret', required: false, sensitive: true, binding: 'secret' }] } }, t)
      .filter(field => fieldBinding(field) !== 'secret');
    expect(authKindFor(anonymous, anonymousFields, '')).toBe('none');
    // A required secret always travels, whatever the placement.
    const required = pluginFields(schemaPlugin(), t);
    expect(authKindFor(schemaPlugin(), required, 'typed')).toBe('bearer');
    // An optional secret is the keyless-local-endpoint case, so the value decides.
    expect(authKindFor(api(), pluginFields(api(), t), '')).toBe('none');
    expect(authKindFor(api(), pluginFields(api(), t), 'typed')).toBe('bearer');
  });
  it('never claims a credential a built-in adapter places itself', () => {
    // `auth_placement = none` on a built-in adapter means the host adds no
    // header; the adapter still needs the credential it was given.
    const builtin = schemaPlugin({ adapter_kind: 'builtin', protocol_profile: { chat_path: 'c', models_path: 'm', auth_placement: 'none' } });
    expect(authKindFor(builtin, pluginFields(builtin, t), 'typed')).toBe('bearer');
  });
  it('fills the vendor origin from the manifest and keeps a closed model list pickable', () => {
    const withDefault = schemaPlugin({
      source_schema: { fields: [{ id: 'base_url', binding: 'base_url', label: { default: 'Endpoint' }, kind: 'url', required: true, sensitive: false, default: 'https://vendor.example/v1' }] },
      model_policy: { allow_custom: false, models: ['only-a', 'only-b'] },
    });
    expect(defaultBaseUrl(withDefault)).toBe('https://vendor.example/v1');
    expect(fixedModels(withDefault)).toEqual(['only-a', 'only-b']);
    // An open policy keeps the free-text box: any name is allowed.
    expect(fixedModels(plugin({ model_policy: { allow_custom: true, models: ['x'] } }))).toEqual([]);
    expect(defaultBaseUrl(plugin())).toBe('');
  });
});

describe('plugin categories', () => {
  const chat = plugin({ id: 'chat-one', name: 'Chat one', category: 'chat' });
  const credential = plugin({ id: 'checkin-one', name: 'Check-in', category: 'credential' });
  it('groups the inventory by lane and opens only the first populated one', async () => {
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [chat, credential], skipped: [] });
    mount(<PluginsPage />);
    await screen.findByRole('heading', { name: '对话能力' });
    // Both lanes are named up front, so the page states what it holds.
    expect(screen.getByRole('heading', { name: '凭据能力' })).toBeTruthy();
    // Chat opens by default; the other lane is a collapsed disclosure.
    expect(screen.getByTestId('plugin-chat-one')).toBeTruthy();
    expect(screen.queryByTestId('plugin-checkin-one')).toBeNull();
    expect(screen.getByRole('button', { name: /凭据能力/ }).getAttribute('aria-expanded')).toBe('false');
  });
  it('opens a collapsed lane on demand and always opens one that matches a search', async () => {
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [chat, credential], skipped: [] });
    mount(<PluginsPage />);
    await screen.findByRole('heading', { name: '对话能力' });
    fireEvent.click(screen.getByRole('button', { name: /凭据能力/ }));
    expect(await screen.findByTestId('plugin-checkin-one')).toBeTruthy();
    // A search hit inside a collapsed lane must be visible, otherwise the box
    // hides its own result.
    fireEvent.click(screen.getByRole('button', { name: /凭据能力/ }));
    fireEvent.change(screen.getByRole('textbox', { name: '搜索协议名称或适配类型' }), { target: { value: 'checkin' } });
    expect(await screen.findByTestId('plugin-checkin-one')).toBeTruthy();
    expect(screen.queryByTestId('plugin-chat-one')).toBeNull();
  });
  it('treats a payload without a category as chat, so an older build still groups', () => {
    const legacy = plugin();
    delete (legacy as { category?: unknown }).category;
    expect(pluginCategory(legacy)).toBe('chat');
    expect(pluginCategory(credential)).toBe('credential');
  });
});
