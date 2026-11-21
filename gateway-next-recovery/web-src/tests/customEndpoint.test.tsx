// @vitest-environment jsdom
//
// The custom endpoint is three fields: protocol, address, API key. This file is
// the regression that keeps it that way.
//
// Why a test and not just a screenshot: the entry point was built twice the wrong
// way — first as an auto-generated empty category, then by reusing `SourceForm`
// with the preset cleared. The second mistake produced a *working* form that
// asked for name, adapter, model ids, verification and enabled-state, which is
// the manual-entry feature verbatim. A passing save therefore proves nothing about
// whether this is the requested screen. What distinguishes it is the field set, so
// that is what is asserted.
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { SourcesPage } from '../src/pages/Sources';
import { nameFromUrl } from '../src/pages/sources/CustomEndpointDrawer';
import { api } from '../src/lib/api';
import type { Plugin, Source } from '../src/lib/types';

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function () { this.setAttribute('open', ''); };
  HTMLDialogElement.prototype.close = function () { this.removeAttribute('open'); };
});
beforeEach(() => {
  const values = new Map<string, string>();
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: {
      getItem: (key: string) => values.get(key) ?? null,
      setItem: (key: string, value: string) => { values.set(key, value); },
      removeItem: (key: string) => { values.delete(key); },
      clear: () => values.clear(),
    },
  });
  vi.spyOn(window, 'confirm').mockReturnValue(true);
  vi.spyOn(api, 'verification').mockResolvedValue({ settings: { enabled: false, models: [] }, revision: 1, checks: [], batches: [], automatic_attempts_today: 0, daily_limit: 20 });
  vi.spyOn(api, 'routes').mockResolvedValue([]);
  vi.spyOn(api, 'providerGroups').mockResolvedValue([]);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

/** The two protocols the gateway can actually speak upstream. */
function plugins(): Plugin[] {
  const base = {
    version: '1.0.0', api_version: 1, description: null, embeddings: false, streaming: true,
    tool_calling: true, vision: false, built_in: true, manifest: null, chat: true,
    model_policy: { allow_custom: true, models: [] },
  } as const;
  return [
    {
      ...base, id: 'openai-compatible', name: 'OpenAI compatible', adapter_kind: 'openai_compatible',
      name_i18n: { default: 'OpenAI compatible', translations: { 'zh-CN': 'OpenAI 兼容' } },
      source_schema: { fields: [{ id: 'base_url', label: { default: 'Base URL' }, kind: 'url', required: true, sensitive: false, binding: 'base_url', default: 'https://api.example/v1' }] },
      protocol_profile: { chat_path: 'chat/completions', models_path: 'models', auth_placement: 'bearer' },
    } as unknown as Plugin,
    {
      ...base, id: 'anthropic', name: 'Anthropic Messages', adapter_kind: 'builtin',
      name_i18n: { default: 'Anthropic Messages', translations: { 'zh-CN': 'Anthropic 协议' } },
      source_schema: { fields: [{ id: 'base_url', label: { default: 'Base URL' }, kind: 'url', required: true, sensitive: false, binding: 'base_url', default: 'https://api.anthropic.com' }] },
      protocol_profile: { chat_path: 'v1/messages', models_path: 'v1/models', auth_placement: 'header', auth_header: 'x-api-key', builtin_id: 'anthropic' },
    } as unknown as Plugin,
  ];
}

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider><SourcesPage /></PreferencesProvider></QueryClientProvider>);
}

async function openCustom() {
  fireEvent.click(await screen.findByTestId('source-add'));
  fireEvent.click(await screen.findByTestId('drawer-custom'));
  return screen.findByTestId('custom-endpoint-drawer');
}

function source(overrides: Partial<Source> = {}): Source {
  return {
    id: 'one', name: 'Existing', base_url: 'https://existing.example/v1', auth_kind: 'bearer',
    plugin_id: 'openai-compatible', enabled: true, allow_private: false, is_demo: false,
    models: [], has_secret: true, status: 'untested', last_error: null, updated_at: 0,
    ...overrides,
  };
}

describe('custom endpoint', () => {
  it('asks for exactly three things and nothing else', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: [], skipped: [] });
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: plugins(), skipped: [] });
    mount();
    const drawer = await openCustom();

    // The three requested fields exist.
    expect(screen.getByTestId('custom-endpoint-url')).toBeTruthy();
    expect(screen.getByTestId('custom-endpoint-key')).toBeTruthy();
    expect(screen.getByTestId('protocol-openai-compatible')).toBeTruthy();
    expect(screen.getByTestId('protocol-anthropic')).toBeTruthy();

    // And the fields that belong to the *other* form do not. This is the assertion
    // that fails if someone wires this entry point back to `SourceForm`.
    expect(drawer.querySelector('[data-testid="source-name"]')).toBeNull();
    expect(drawer.querySelector('[data-testid="source-form"]')).toBeNull();
    // The adapter is decided by the protocol, so the form has no adapter selector.
    // Scoped to the form: the drawer shell carries a language <select> of its own,
    // and counting that as a form control would make this assertion fail for a
    // reason that has nothing to do with the form's field set.
    expect(drawer.querySelector('[data-testid="custom-endpoint-form"] select')).toBeNull();
    // Model ids are fetched, not typed; verification and enabled-state are decided
    // by the save, not asked.
    expect(drawer.textContent).not.toContain('模型 ID');
    expect(drawer.textContent).not.toContain('启用此上游');
    expect(drawer.textContent).not.toContain('模型验证');
  });

  it('offers exactly the two protocols the gateway can speak upstream', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: [], skipped: [] });
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: plugins(), skipped: [] });
    mount();
    const drawer = await openCustom();
    const choices = drawer.querySelectorAll('[data-testid^="protocol-"]');
    // A third option would be a protocol with no adapter behind it, which is the
    // capability lie the requirements forbid.
    expect(choices).toHaveLength(2);
  });

  it('derives the name from the address instead of asking for one', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: [], skipped: [] });
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: plugins(), skipped: [] });
    const save = vi.spyOn(api, 'saveSource').mockResolvedValue(source({ name: 'api.vendor.test' }));
    mount();
    await openCustom();
    fireEvent.change(screen.getByTestId('custom-endpoint-url'), { target: { value: 'https://api.vendor.test/v1' } });
    fireEvent.change(screen.getByTestId('custom-endpoint-key'), { target: { value: 'sk-test' } });
    fireEvent.click(screen.getByTestId('custom-endpoint-save'));
    await waitFor(() => expect(save).toHaveBeenCalled());
    expect(save.mock.calls[0][0]).toMatchObject({
      name: 'api.vendor.test',
      base_url: 'https://api.vendor.test/v1',
      secret: 'sk-test',
      // Chosen, not asked.
      plugin_id: 'openai-compatible',
      enabled: true,
      // Not asked, so not sent as a list of one.
      models: [],
    });
  });

  it('sends the chosen protocol as the adapter, so the request is actually built differently', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: [], skipped: [] });
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: plugins(), skipped: [] });
    const save = vi.spyOn(api, 'saveSource').mockResolvedValue(source({ plugin_id: 'anthropic' }));
    mount();
    await openCustom();
    fireEvent.click(screen.getByTestId('protocol-anthropic'));
    fireEvent.change(screen.getByTestId('custom-endpoint-url'), { target: { value: 'https://proxy.example' } });
    fireEvent.change(screen.getByTestId('custom-endpoint-key'), { target: { value: 'sk-ant' } });
    fireEvent.click(screen.getByTestId('custom-endpoint-save'));
    await waitFor(() => expect(save).toHaveBeenCalled());
    expect(save.mock.calls[0][0].plugin_id).toBe('anthropic');
  });

  it('prefills the default origin of the chosen protocol while the address is empty', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: [], skipped: [] });
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: plugins(), skipped: [] });
    mount();
    await openCustom();
    fireEvent.click(screen.getByTestId('protocol-anthropic'));
    // Typing the vendor's origin from memory is not a decision the operator should
    // have to make; the manifest already knows it.
    await waitFor(() => expect((screen.getByTestId('custom-endpoint-url') as HTMLInputElement).value).toBe('https://api.anthropic.com'));
  });

  it('never overwrites an address the operator already typed', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: [], skipped: [] });
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: plugins(), skipped: [] });
    mount();
    await openCustom();
    fireEvent.change(screen.getByTestId('custom-endpoint-url'), { target: { value: 'https://my-proxy.example' } });
    fireEvent.click(screen.getByTestId('protocol-anthropic'));
    // Switching the protocol must not discard what was typed: the address is the
    // operator's input, the default is only a convenience.
    expect((screen.getByTestId('custom-endpoint-url') as HTMLInputElement).value).toBe('https://my-proxy.example');
  });

  it('refuses a malformed address with a translated message', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: [], skipped: [] });
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: plugins(), skipped: [] });
    const save = vi.spyOn(api, 'saveSource');
    mount();
    await openCustom();
    // A non-empty but unparseable address passes the browser's own `required`
    // check, so this reaches the handler and must be named there.
    fireEvent.change(screen.getByTestId('custom-endpoint-url'), { target: { value: 'not a url' } });
    fireEvent.change(screen.getByTestId('custom-endpoint-key'), { target: { value: 'sk-test' } });
    fireEvent.click(screen.getByTestId('custom-endpoint-save'));
    expect(save).not.toHaveBeenCalled();
    expect((await screen.findByRole('alert')).textContent).toContain('HTTP');
  });

  it('does not submit at all while the address or the key is empty', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: [], skipped: [] });
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: plugins(), skipped: [] });
    const save = vi.spyOn(api, 'saveSource');
    mount();
    await openCustom();
    // Both fields are `required`, so the browser blocks submission before the
    // handler runs. Asserting on the attribute rather than simulating a native
    // validation bubble: jsdom does not implement that bubble, and a test that
    // pretended to see it would pass for a reason the browser never provides.
    expect((screen.getByTestId('custom-endpoint-url') as HTMLInputElement).required).toBe(true);
    expect((screen.getByTestId('custom-endpoint-key') as HTMLInputElement).required).toBe(true);
    fireEvent.click(screen.getByTestId('custom-endpoint-save'));
    expect(save).not.toHaveBeenCalled();
  });

  it('reports the model count when the endpoint answers, and does not block on failure', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([]);
    vi.spyOn(api, 'providers').mockResolvedValue({ providers: [], skipped: [] });
    vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: plugins(), skipped: [] });
    const probe = vi.spyOn(api, 'probeModels').mockResolvedValue({ base_url: 'https://api.vendor.test', models: ['m-a', 'm-b', 'm-c'], status: 'ok', duration_ms: 12, error_code: null });
    mount();
    await openCustom();
    fireEvent.change(screen.getByTestId('custom-endpoint-url'), { target: { value: 'https://api.vendor.test' } });
    fireEvent.change(screen.getByTestId('custom-endpoint-key'), { target: { value: 'sk-test' } });
    fireEvent.click(screen.getByText('从端点获取模型'));
    await waitFor(() => expect(probe).toHaveBeenCalled());
    // The probe uses the credential for this call only, and the same private-network
    // policy the save will use — otherwise a fetch could succeed where saving fails.
    expect(probe.mock.calls[0][0]).toMatchObject({ base_url: 'https://api.vendor.test', secret: 'sk-test', allow_private: false, plugin_id: 'openai-compatible' });
    expect(await screen.findByText(/3 个模型/)).toBeTruthy();
  });
});

describe('nameFromUrl', () => {
  it('uses the host and keeps a non-default port', () => {
    expect(nameFromUrl('https://api.vendor.test/v1')).toBe('api.vendor.test');
    expect(nameFromUrl('https://api.vendor.test:8443/v1')).toBe('api.vendor.test:8443');
    expect(nameFromUrl('http://localhost:8080')).toBe('localhost:8080');
  });

  it('drops the default port so two spellings of one endpoint agree', () => {
    expect(nameFromUrl('https://api.vendor.test:443/v1')).toBe('api.vendor.test');
    expect(nameFromUrl('http://api.vendor.test:80/v1')).toBe('api.vendor.test');
  });

  it('returns nothing for input that is not an address', () => {
    expect(nameFromUrl('')).toBe('');
    expect(nameFromUrl('api.vendor.test')).toBe('');
    expect(nameFromUrl('not a url')).toBe('');
  });
});
