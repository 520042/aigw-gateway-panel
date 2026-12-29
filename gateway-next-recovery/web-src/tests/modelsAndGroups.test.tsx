// @vitest-environment jsdom
//
// Models and groups are the union of Provider connections. The page has two
// surfaces: route groups (the callable names) and the read-only catalogue.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { ModelsPage } from '../src/pages/Models';
import { api } from '../src/lib/api';
import type { ModelCatalogue, ProviderConnection, RouteGroup } from '../src/lib/types';

const connection = (overrides: Partial<ProviderConnection> = {}): ProviderConnection => ({
  id: 'pc_a', provider_id: 'river', display_name: 'River', site: null,
  implementation_kind: 'first_party', implementation_id: 'openai-compatible',
  package_name: null, package_version: null, package_sha256: null,
  execution_fingerprint: null, base_url: 'https://river.example/v1', allow_private: false,
  auth_kind: 'none', credential_ref: null, capabilities: ['chat', 'models'], checkin_enabled: true,
  enabled: true, status: 'ready', last_error: null, revision: 1, created_at: 1, updated_at: 1, ...overrides,
});

function catalogue(models: ModelCatalogue['connections'][number]['models']): ModelCatalogue {
  return {
    connections: [{
      id: 'pc_a', provider_id: 'river', display_name: 'River', enabled: true,
      capabilities: ['chat', 'models'], models,
    }],
  };
}

const modelA = {
  model: 'model-a', display_name: null, owned_by: 'acme', context_window: 128000,
  max_output_tokens: null, modalities: ['text'], reasoning: false, free: false,
  status: 'available', in_groups: [],
};

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider><ModelsPage /></PreferencesProvider></QueryClientProvider>);
}

beforeEach(() => {
  const values = new Map<string, string>();
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: { getItem: (k: string) => values.get(k) ?? null, setItem: (k: string, v: string) => { values.set(k, v); }, removeItem: (k: string) => { values.delete(k); }, clear: () => values.clear() },
  });
  vi.spyOn(window, 'confirm').mockReturnValue(true);
  vi.spyOn(api, 'providerConnections').mockResolvedValue([connection()]);
  vi.spyOn(api, 'groups').mockResolvedValue([] as RouteGroup[]);
  vi.spyOn(api, 'modelCatalogue').mockResolvedValue(catalogue([modelA]));
  vi.spyOn(api, 'foundGroups').mockResolvedValue({ on: false, groups: [] });
  vi.spyOn(api, 'setFoundGroups').mockResolvedValue({ on: false, groups: [] });
  vi.spyOn(api, 'switchFoundGroup').mockResolvedValue({ on: false, groups: [] });
  vi.spyOn(api, 'copyGroup').mockResolvedValue({
    format: 'gateway-next/route-group', version: 1, name: 'hand-copy',
    description: null, strategy: 'order', members: [],
  });
  vi.spyOn(api, 'shareGroup').mockResolvedValue({
    format: 'gateway-next/route-group', version: 1, name: 'hand',
    description: null, strategy: 'order',
    members: [{ provider: 'river', model: 'model-a', weight: 1 }],
  });
  vi.spyOn(api, 'importGroup').mockResolvedValue({ name: 'hand', members: 1, missing: [], replaced: false });
  vi.spyOn(api, 'switchGroup').mockResolvedValue({ name: 'hand', enabled: true });
  vi.spyOn(api, 'orderGroups').mockResolvedValue({ order: [] });
  vi.spyOn(api, 'pluginPanels').mockResolvedValue({ panels: [], pages: [], entries: [] });
  vi.spyOn(api, 'keys').mockResolvedValue([
    { id: 'key_1', label: 'one', prefix: 'gwk_demo', enabled: true, created_at: 1 },
  ]);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('connections and groups', () => {
  it('shows a group query failure in place instead of pretending there are no groups', async () => {
    vi.mocked(api.groups).mockRejectedValue(new Error('groups backend unavailable'));
    mount();
    const panel = await screen.findByTestId('group-panel');
    expect(await within(panel).findByRole('alert')).toBeTruthy();
    expect(within(panel).getByRole('alert').textContent).toContain('操作未完成');
    expect(within(panel).queryByText('还没有路由分组')).toBeNull();
  });
  it('shows route groups and the read-only catalogue as two tabs', async () => {
    mount();
    expect(await screen.findByTestId('group-panel')).toBeTruthy();
    expect(screen.getByTestId('models-tab-catalogue')).toBeTruthy();
    // The global alias editor no longer lives on this page.
    expect(screen.queryByTestId('route-panel')).toBeNull();
    fireEvent.click(screen.getByTestId('models-tab-catalogue'));
    expect(await screen.findByTestId('model-catalogue')).toBeTruthy();
    fireEvent.click(within(screen.getByTestId('catalogue-source-pc_a')).getByRole('button'));
    expect(await screen.findByText('model-a')).toBeTruthy();
  });

  it('pages long model lists and searches beyond the displayed page', async () => {
    vi.mocked(api.modelCatalogue).mockResolvedValue(catalogue(
      Array.from({ length: 82 }, (_, index) => ({ ...modelA, model: `fixture-${index}` })),
    ));
    mount();
    fireEvent.click(screen.getByTestId('models-tab-catalogue'));
    const region = await screen.findByTestId('model-catalogue');
    expect(within(region).queryAllByTestId(/^catalogue-model-fixture-/)).toHaveLength(0);
    fireEvent.click(within(screen.getByTestId('catalogue-source-pc_a')).getByRole('button'));
    expect(await within(region).findAllByTestId(/^catalogue-model-fixture-/)).toHaveLength(40);
    fireEvent.click(within(region).getByRole('button', { name: '下一页' }));
    expect(within(region).getByTestId('catalogue-model-fixture-40')).toBeTruthy();
    expect(within(region).queryByTestId('catalogue-model-fixture-0')).toBeNull();
    fireEvent.change(within(region).getByTestId('catalogue-search'), { target: { value: 'fixture-81' } });
    expect(within(region).getByTestId('catalogue-model-fixture-81')).toBeTruthy();
    expect(within(region).queryByRole('button', { name: '下一页' })).toBeNull();
    fireEvent.change(within(region).getByTestId('catalogue-search'), { target: { value: '' } });
    expect(within(region).getByTestId('catalogue-model-fixture-0')).toBeTruthy();
  });

  it('switches one found group off and offers it back under "switched off"', async () => {
    const on = {
      on: true,
      groups: [{
        name: 'auto-glm-5.3', model: 'glm-5.3', ref: 'group/auto-glm-5.3', providers: 2,
        members: [
          { source_id: 'pc_a', model: 'glm-5.3', display_name: 'River', provider_id: 'river' },
          { source_id: 'pc_b', model: 'glm-5.3', display_name: 'Other', provider_id: 'other' },
        ],
      }],
      skip: [], off: [] as string[],
      skippable: [{ id: 'river', name: 'River', skipped: false }],
    };
    const off = { ...on, groups: [], off: ['auto-glm-5.3'] };
    vi.mocked(api.foundGroups).mockResolvedValueOnce(on).mockResolvedValue(off);
    const toggle = vi.spyOn(api, 'switchFoundGroup').mockResolvedValue(off);
    mount();
    const row = await screen.findByTestId('found-group-auto-glm-5.3');
    fireEvent.click(within(row).getByTestId('found-switch-auto-glm-5.3'));
    await waitFor(() => expect(toggle).toHaveBeenCalledWith('auto-glm-5.3', false));
    expect(await screen.findByTestId('found-groups-off')).toBeTruthy();
    expect(screen.getByTestId('found-on-auto-glm-5.3')).toBeTruthy();
  });

  it('names the members of a found group in one line, like a stored group', async () => {
    vi.mocked(api.foundGroups).mockResolvedValue({
      on: true,
      groups: [{
        name: 'auto-glm-5.3', model: 'glm-5.3', ref: 'group/auto-glm-5.3', providers: 2,
        members: [
          { source_id: 'pc_a', model: 'glm-5.3', display_name: 'River', provider_id: 'river' },
          { source_id: 'pc_b', model: 'glm-5.3', display_name: 'Other', provider_id: 'other' },
        ],
      }],
      skip: [], off: [], skippable: [],
    });
    mount();
    const line = await screen.findByTestId('found-members-line-auto-glm-5.3');
    expect(line.textContent).toContain('River · glm-5.3 → Other · glm-5.3');
  });

  it('skips a provider from found groups', async () => {
    const state = {
      on: true, groups: [], skip: [] as string[], off: [] as string[],
      skippable: [{ id: 'river', name: 'River', skipped: false }],
    };
    vi.mocked(api.foundGroups).mockResolvedValue(state);
    const set = vi.spyOn(api, 'setFoundGroups').mockResolvedValue({ ...state, skip: ['river'] });
    mount();
    const panel = await screen.findByTestId('found-groups-skip');
    fireEvent.click(within(panel).getByTestId('found-skip-river'));
    await waitFor(() => expect(set).toHaveBeenCalledWith(true, ['river']));
  });

  it('turns on found groups and lists them read-only', async () => {
    const found = {
      on: true,
      groups: [{
        name: 'auto-glm-5.3', model: 'glm-5.3', ref: 'group/auto-glm-5.3', providers: 2,
        members: [
          { source_id: 'pc_a', model: 'glm-5.3', display_name: 'River', provider_id: 'river' },
          { source_id: 'pc_b', model: 'glm-5.3', display_name: 'Other', provider_id: 'other' },
        ],
      }],
    };
    vi.mocked(api.foundGroups).mockResolvedValueOnce({ on: false, groups: [] }).mockResolvedValue(found);
    const set = vi.spyOn(api, 'setFoundGroups').mockResolvedValue(found);
    mount();
    const toggle = await screen.findByTestId('found-groups-toggle');
    fireEvent.click(toggle);
    await waitFor(() => expect(set).toHaveBeenCalledWith(true));
    const row = await screen.findByTestId('found-group-auto-glm-5.3');
    expect(row.textContent).toContain('group/auto-glm-5.3');
    // Found groups are computed: no save or delete editor is offered.
    expect(within(row).queryByTestId('group-save')).toBeNull();
  });

  it('shows a model price and where it came from, and nothing when unpriced', async () => {
    vi.mocked(api.modelCatalogue).mockResolvedValue(catalogue([
      {
        ...modelA,
        price: {
          input: 3, output: 15, cache_read: 0.3, cache_write: null,
          over_200k: { input: 6, output: 30, cache_read: 0.6, cache_write: null },
          source: 'models.dev',
        },
      },
      { ...modelA, model: 'model-b' },
    ]));
    mount();
    fireEvent.click(await screen.findByTestId('models-tab-catalogue'));
    fireEvent.click(within(await screen.findByTestId('catalogue-source-pc_a')).getByRole('button'));
    const badge = await screen.findByTestId('model-price-model-a');
    expect(badge.textContent).toContain('$3/$15');
    const title = badge.getAttribute('title') ?? '';
    expect(title).toContain('models.dev');
    expect(title).toContain('200k');
    expect(screen.queryByTestId('model-price-model-b')).toBeNull();
  });

  it('creates a group from the new-group editor and saves its name', async () => {
    const save = vi.spyOn(api, 'saveGroup').mockResolvedValue({
      name: 'hand', description: null, strategy: 'order', members: [], enabled: true, position: 0, patterns: [],
    });
    mount();
    fireEvent.click(await screen.findByTestId('group-new'));
    fireEvent.change(await screen.findByTestId('group-name-input'), { target: { value: 'hand' } });
    fireEvent.click(screen.getByTestId('group-save'));
    await waitFor(() => expect(save).toHaveBeenCalledWith({
      name: 'hand', description: null, members: [], strategy: 'order', patterns: [], nested: [],
      picked: null, affinity: 'off', accounts: [], keys: [], rules: [], tiers: [],
    }));
  });

  it('shows the members of a closed group as a member line with its strategy', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([
      connection({ id: 'pc_a', display_name: 'River' }),
      connection({ id: 'pc_b', display_name: 'Lake' }),
    ]);
    vi.mocked(api.groups).mockResolvedValue([{
      name: 'hand', description: null, strategy: 'order', enabled: true, position: 0,
      members: [
        { source_id: 'pc_a', model: 'model-a', weight: 1, enabled: true },
        { source_id: 'pc_b', model: 'model-b', weight: 1, enabled: false },
      ],
    }]);
    mount();
    const line = await screen.findByTestId('group-members-line-hand');
    // Provider and model are one piece, joined by the order arrow.
    expect(line.textContent).toContain('River · model-a → Lake · model-b');
    expect(line.textContent).toContain('已停用');
    // The routing of the closed row is a control, not just a label: it shows
    // the current mode and can be switched without opening the editor.
    const switcher = await screen.findByTestId('group-strategy-hand') as HTMLSelectElement;
    expect(switcher.value).toBe('order');
    expect(switcher.selectedOptions[0].textContent).toBe('按列出顺序');
  });

  it('saves the routing picked on a closed row without opening its editor', async () => {
    vi.mocked(api.groups).mockResolvedValue([{
      name: 'hand', description: null, strategy: 'order', enabled: true, position: 0,
      members: [{ source_id: 'pc_a', model: 'model-a', weight: 1, enabled: true }],
    }]);
    const save = vi.spyOn(api, 'saveGroup').mockResolvedValue({
      name: 'hand', description: null, strategy: 'rotate', members: [], enabled: true, position: 0, patterns: [],
    });
    mount();

    const switcher = await screen.findByTestId('group-strategy-hand') as HTMLSelectElement;
    fireEvent.change(switcher, { target: { value: 'rotate' } });

    await waitFor(() => expect(save).toHaveBeenCalled());
    expect(save.mock.calls.at(-1)![0].strategy).toBe('rotate');
    // The editor stayed closed: the change went straight to the server.
    expect(screen.getByTestId('group-head-hand').getAttribute('aria-expanded')).toBe('false');
  });

  it('shows a non-default weight beside a member on a weighted group', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([connection({ id: 'pc_a', display_name: 'River' })]);
    vi.mocked(api.groups).mockResolvedValue([{
      name: 'w', description: null, strategy: 'weighted', enabled: true, position: 0,
      members: [
        { source_id: 'pc_a', model: 'model-a', weight: 3, enabled: true },
        { source_id: 'pc_a', model: 'model-b', weight: 1, enabled: true },
      ],
    }]);
    mount();
    const line = await screen.findByTestId('group-members-line-w');
    expect(line.textContent).toContain('River · model-a (权重 3), River · model-b');
    expect(line.textContent).not.toContain('权重 1');
  });

  it('cuts a long member list to four names and a +N hint', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([connection({ id: 'pc_a', display_name: 'River' })]);
    vi.mocked(api.groups).mockResolvedValue([{
      name: 'many', description: null, strategy: 'rotate', enabled: true, position: 0,
      members: Array.from({ length: 7 }, (_, index) => ({ source_id: 'pc_a', model: `model-${index}`, weight: 1, enabled: true })),
    }]);
    mount();
    const line = await screen.findByTestId('group-members-line-many');
    expect(line.textContent).toContain('River · model-0, River · model-1, River · model-2, River · model-3');
    expect(line.textContent).toContain('另 3 个');
    expect(line.textContent).not.toContain('model-4');
    expect(line.getAttribute('title')).toContain('model-6');
  });

  it('keeps Save disabled until a stored group is edited', async () => {
    vi.mocked(api.groups).mockResolvedValue([{
      name: 'hand', description: null, strategy: 'order', members: [], enabled: true, position: 0,
    }]);
    const save = vi.spyOn(api, 'saveGroup').mockResolvedValue({
      name: 'hand', description: null, strategy: 'rotate', members: [],
      enabled: true, position: 0, patterns: [],
    });
    mount();
    const row = await screen.findByTestId('group-hand');
    fireEvent.click(within(row).getByTestId('group-head-hand'));
    expect((within(row).getByTestId('group-save') as HTMLButtonElement).disabled).toBe(true);
    // The description field is gone from the editor; the strategy is the
    // cheapest real edit left, and it must still mark the draft dirty.
    expect(within(row).queryByTestId('group-description-input')).toBeNull();
    fireEvent.change(within(row).getByTestId('group-strategy-hand'), { target: { value: 'rotate' } });
    expect((within(row).getByTestId('group-save') as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(within(row).getByTestId('group-save'));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({
      name: 'hand', strategy: 'rotate',
    })));
  });

  it('folds a long member list behind a show-all control', async () => {
    const members = Array.from({ length: 15 }, (_, index) => ({
      source_id: 'pc_a', model: `model-${index}`, weight: 1, enabled: true,
    }));
    vi.mocked(api.groups).mockResolvedValue([{
      name: 'free', description: null, strategy: 'order', members, enabled: true, position: 0,
    }]);
    mount();
    const row = await screen.findByTestId('group-free');
    fireEvent.click(within(row).getByTestId('group-head-free'));
    expect(within(row).getByTestId('group-member-enabled-11')).toBeTruthy();
    expect(within(row).queryByTestId('group-member-enabled-12')).toBeNull();
    fireEvent.click(within(row).getByTestId('group-members-more'));
    expect(within(row).getByTestId('group-member-enabled-14')).toBeTruthy();
  });

  it('scrolls the new draft into view when a template is applied', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([
      connection(),
      connection({ id: 'pc_b', provider_id: 'lake', display_name: 'Lake' }),
    ]);
    vi.mocked(api.modelCatalogue).mockResolvedValue({
      connections: [
        { id: 'pc_a', provider_id: 'river', display_name: 'River', enabled: true, capabilities: ['chat', 'models'], models: [modelA] },
        { id: 'pc_b', provider_id: 'lake', display_name: 'Lake', enabled: true, capabilities: ['chat', 'models'], models: [{ ...modelA, model: 'model-b' }] },
      ],
    });
    const scroll = vi.fn();
    const original = HTMLElement.prototype.scrollIntoView;
    HTMLElement.prototype.scrollIntoView = scroll;
    try {
      mount();
      fireEvent.click(await screen.findByTestId('group-templates'));
      const use = await screen.findByTestId('group-template-use-steady');
      expect((use as HTMLButtonElement).disabled).toBe(false);
      fireEvent.click(use);
      expect(await screen.findByTestId('group-draft')).toBeTruthy();
      await waitFor(() => expect(scroll).toHaveBeenCalled());
    } finally {
      HTMLElement.prototype.scrollIntoView = original;
    }
  });

  it('adds a model through one searchable picker, not two native selects', async () => {
    vi.mocked(api.groups).mockResolvedValue([{ name: 'hand', description: null, strategy: 'order', members: [], enabled: true, position: 0 }]);
    const save = vi.spyOn(api, 'saveGroup').mockResolvedValue({
      name: 'hand', description: null, strategy: 'order',
      members: [{ source_id: 'pc_a', model: 'model-a', weight: 1, enabled: true }],
      enabled: true, position: 0, patterns: [],
    });
    mount();
    const row = await screen.findByTestId('group-hand');
    fireEvent.click(within(row).getByTestId('group-head-hand'));
    fireEvent.change(await within(row).findByTestId('model-picker-input'), { target: { value: 'model-a' } });
    fireEvent.click(await within(row).findByTestId('model-picker-option-pc_a-model-a'));
    fireEvent.click(within(row).getByTestId('group-save'));
    await waitFor(() => expect(save).toHaveBeenCalledWith({
      name: 'hand', description: null, strategy: 'order',
      members: [{ source_id: 'pc_a', model: 'model-a', weight: 1 }], patterns: [], nested: [],
      picked: null, affinity: 'off', accounts: [], keys: [], rules: [], tiers: [],
    }));
  });

  it('adds a pattern member and saves it with the group', async () => {
    vi.mocked(api.groups).mockResolvedValue([{
      name: 'hand', description: null, strategy: 'order',
      members: [], enabled: true, position: 0, patterns: [],
    }]);
    const save = vi.spyOn(api, 'saveGroup').mockResolvedValue({
      name: 'hand', description: null, strategy: 'order', members: [],
      patterns: [{ pattern: 'free:opencode-zen/*', weight: 1 }],
      enabled: true, position: 0,
    });
    mount();
    const row = await screen.findByTestId('group-hand');
    fireEvent.click(within(row).getByTestId('group-head-hand'));
    fireEvent.change(await within(row).findByTestId('group-pattern-input'), {
      target: { value: 'free:opencode-zen/*' },
    });
    fireEvent.click(within(row).getByTestId('group-pattern-add'));
    fireEvent.click(within(row).getByTestId('group-save'));
    await waitFor(() => expect(save).toHaveBeenCalledWith({
      name: 'hand', description: null, strategy: 'order', members: [],
      patterns: [{ pattern: 'free:opencode-zen/*', weight: 1 }], nested: [],
      picked: null, affinity: 'off', accounts: [], keys: [], rules: [], tiers: [],
    }));
  });

  it('copies a group under a new name and exports it as text', async () => {
    vi.mocked(api.groups).mockResolvedValue([{
      name: 'hand', description: null, strategy: 'order',
      members: [{ source_id: 'pc_a', model: 'model-a', weight: 1 }], enabled: true, position: 0, patterns: [],
    }]);
    const copy = vi.spyOn(api, 'copyGroup').mockResolvedValue({
      format: 'gateway-next/route-group', version: 1, name: 'hand-copy',
      description: null, strategy: 'order', members: [],
    });
    mount();
    const row = await screen.findByTestId('group-hand');
    fireEvent.click(within(row).getByTestId('group-head-hand'));
    fireEvent.click(await within(row).findByTestId('group-copy-hand'));
    const input = await screen.findByTestId('prompt-input') as HTMLInputElement;
    expect(input.value).toBe('hand-copy');
    fireEvent.click(screen.getByTestId('prompt-ok'));
    await waitFor(() => expect(copy).toHaveBeenCalledWith('hand', 'hand-copy'));
    fireEvent.click(within(row).getByTestId('group-share-hand'));
    const drawer = await screen.findByTestId('group-share-drawer');
    expect((within(drawer).getByTestId('group-share-text') as HTMLTextAreaElement).value)
      .toContain('gateway-next/route-group');
  });

  it('imports a shared group and reports members this machine lacks', async () => {
    const importGroup = vi.spyOn(api, 'importGroup').mockResolvedValue({
      name: 'hand', members: 1, missing: [{ provider: 'gone', model: 'x' }], replaced: false,
    });
    mount();
    fireEvent.click(await screen.findByTestId('group-import-toggle'));
    fireEvent.change(await screen.findByTestId('group-import-text'), {
      target: { value: '{"format":"gateway-next/route-group","version":1,"name":"hand","strategy":"order","members":[]}' },
    });
    fireEvent.click(screen.getByTestId('group-import-submit'));
    await waitFor(() => expect(importGroup).toHaveBeenCalledWith(
      '{"format":"gateway-next/route-group","version":1,"name":"hand","strategy":"order","members":[]}', false,
    ));
    expect(await screen.findByText(/1 个成员/)).toBeTruthy();
  });

  it('switches a group off without touching its members', async () => {
    vi.mocked(api.groups).mockResolvedValue([{
      name: 'hand', description: null, strategy: 'order',
      members: [{ source_id: 'pc_a', model: 'model-a', weight: 1 }], enabled: true, position: 0, patterns: [],
    }]);
    const toggle = vi.spyOn(api, 'switchGroup').mockResolvedValue({ name: 'hand', enabled: false });
    mount();
    const row = await screen.findByTestId('group-hand');
    fireEvent.click(within(row).getByTestId('group-switch-hand'));
    await waitFor(() => expect(toggle).toHaveBeenCalledWith('hand', false));
  });

  it('reorders groups by dragging one onto another', async () => {
    const group = (name: string, position: number) => ({
      name, description: null, strategy: 'order' as const,
      members: [{ source_id: 'pc_a', model: 'model-a', weight: 1 }], enabled: true, position, patterns: [],
    });
    vi.mocked(api.groups).mockResolvedValue([group('a', 0), group('b', 1), group('c', 2)]);
    const order = vi.spyOn(api, 'orderGroups').mockResolvedValue({ order: ['b', 'c', 'a'] });
    mount();

    const grip = await screen.findByTestId('group-grip-a');
    const target = await screen.findByTestId('group-c');
    // jsdom has no DataTransfer: a stub with the two methods the handler uses.
    const dataTransfer = { setData: vi.fn(), effectAllowed: '' };
    fireEvent.dragStart(grip, { dataTransfer });
    fireEvent.dragOver(target, { dataTransfer });
    fireEvent.drop(target, { dataTransfer });

    await waitFor(() => expect(order).toHaveBeenCalledWith(['b', 'c', 'a']));
    expect(dataTransfer.setData).toHaveBeenCalledWith('text/plain', 'a');
  });

  it('deletes the groups ticked in selection mode after one confirmation', async () => {
    const group = (name: string, position: number) => ({
      name, description: null, strategy: 'order' as const,
      members: [{ source_id: 'pc_a', model: 'model-a', weight: 1 }], enabled: true, position, patterns: [],
    });
    vi.mocked(api.groups).mockResolvedValue([group('a', 0), group('b', 1), group('c', 2)]);
    const remove = vi.spyOn(api, 'deleteGroup').mockResolvedValue(undefined as never);
    mount();

    fireEvent.click(await screen.findByTestId('group-select-toggle'));
    fireEvent.click(await screen.findByTestId('group-pick-a'));
    fireEvent.click(screen.getByTestId('group-pick-c'));
    expect(screen.getByTestId('group-pick-bar').textContent).toContain('已选 2 个');

    fireEvent.click(screen.getByTestId('group-delete-selected'));
    fireEvent.click(await screen.findByTestId('confirm-ok'));

    await waitFor(() => expect(remove).toHaveBeenCalledTimes(2));
    expect(remove.mock.calls.map(call => call[0])).toEqual(['a', 'c']);
  });

  it('orders a group row by dragging it, with no up/down buttons left', async () => {
    vi.mocked(api.groups).mockResolvedValue([
      {
        name: 'first', description: null, strategy: 'order',
        members: [{ source_id: 'pc_a', model: 'model-a', weight: 1 }], enabled: true, position: 0, patterns: [],
      },
      {
        name: 'second', description: null, strategy: 'order',
        members: [{ source_id: 'pc_a', model: 'model-a', weight: 1 }], enabled: true, position: 1, patterns: [],
      },
    ]);
    const order = vi.spyOn(api, 'orderGroups').mockResolvedValue({ order: ['second', 'first'] });
    mount();
    const second = await screen.findByTestId('group-second');
    // The arrows are gone: a header row that carries the name, the ref, the
    // badges and the member line cannot also carry two buttons nobody used.
    expect(within(second).queryByTestId('group-up-second')).toBeNull();
    expect(within(second).queryByTestId('group-down-second')).toBeNull();
    const dataTransfer = { setData: vi.fn(), effectAllowed: '' };
    fireEvent.dragStart(within(second).getByTestId('group-grip-second'), { dataTransfer });
    const first = screen.getByTestId('group-first');
    fireEvent.dragOver(first, { dataTransfer });
    fireEvent.drop(first, { dataTransfer });
    await waitFor(() => expect(order).toHaveBeenCalledWith(['second', 'first']));
  });

  it('pauses a member without removing its place and saves enabled=false', async () => {
    vi.mocked(api.groups).mockResolvedValue([{
      name: 'hand', description: null, strategy: 'order',
      members: [{ source_id: 'pc_a', model: 'model-a', weight: 1 }],
      enabled: true, position: 0, patterns: [],
    }]);
    const save = vi.spyOn(api, 'saveGroup').mockResolvedValue({
      name: 'hand', description: null, strategy: 'order',
      members: [{ source_id: 'pc_a', model: 'model-a', weight: 1, enabled: false }],
      enabled: true, position: 0, patterns: [],
    });
    mount();
    const row = await screen.findByTestId('group-hand');
    fireEvent.click(within(row).getByTestId('group-head-hand'));
    fireEvent.click(await within(row).findByTestId('group-member-enabled-0'));
    fireEvent.click(within(row).getByTestId('group-save'));
    await waitFor(() => expect(save).toHaveBeenCalledWith({
      name: 'hand', description: null, strategy: 'order',
      members: [{ source_id: 'pc_a', model: 'model-a', weight: 1, enabled: false }], patterns: [], nested: [],
      picked: null, affinity: 'off', accounts: [], keys: [], rules: [], tiers: [],
    }));
  });

  it('copies a found group into an editable draft so it can be reordered', async () => {
    const found = {
      on: true,
      groups: [{
        name: 'auto-glm-5.3', model: 'glm-5.3', ref: 'group/auto-glm-5.3', providers: 2,
        members: [
          { source_id: 'pc_a', model: 'glm-5.3', display_name: 'River', provider_id: 'river' },
          { source_id: 'pc_b', model: 'glm-5.3', display_name: 'Other', provider_id: 'other' },
        ],
      }],
    };
    vi.mocked(api.foundGroups).mockResolvedValue(found);
    mount();
    const row = await screen.findByTestId('found-group-auto-glm-5.3');
    fireEvent.click(within(row).getByTestId('found-head-auto-glm-5.3'));
    fireEvent.click(await within(row).findByTestId('found-adopt-auto-glm-5.3'));
    expect((await screen.findByTestId('group-name-input') as HTMLInputElement).value).toBe('auto-glm-5.3');
    expect(document.querySelectorAll('[data-testid="group-draft"] .group-members li').length).toBe(2);
  });

  it('nests one group inside another, excludes cycles, and saves the removal', async () => {
    vi.mocked(api.groups).mockResolvedValue([
      {
        name: 'outer', description: null, strategy: 'order', members: [], enabled: true, position: 0,
        patterns: [], nested: [{ name: 'inner', weight: 1 }],
      },
      {
        name: 'inner', description: null, strategy: 'order', members: [], enabled: true, position: 1,
        patterns: [], nested: [],
      },
      {
        name: 'other', description: null, strategy: 'order', members: [], enabled: true, position: 2,
        patterns: [], nested: [],
      },
    ]);
    const save = vi.spyOn(api, 'saveGroup').mockResolvedValue({
      name: 'inner', description: null, strategy: 'order', members: [],
      enabled: true, position: 1, patterns: [], nested: [{ name: 'other', weight: 1 }],
    });
    mount();
    const outer = await screen.findByTestId('group-outer');
    fireEvent.click(within(outer).getByTestId('group-head-outer'));
    // The stored reference is shown as group/<name>; removing it saves an empty
    // list so the reference is actually gone, not merely hidden.
    expect(within(outer).getByText('group/inner')).toBeTruthy();
    fireEvent.click(within(outer).getByTestId('group-nested-remove-0'));
    fireEvent.click(within(outer).getByTestId('group-save'));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({
      name: 'outer', nested: [],
    })));

    const inner = screen.getByTestId('group-inner');
    fireEvent.click(within(inner).getByTestId('group-head-inner'));
    const select = within(inner).getByTestId('group-nested-select') as HTMLSelectElement;
    const values = [...select.options].map(option => option.value);
    // outer already holds inner, so nesting outer here would close a loop; the
    // choice is not offered at all.
    expect(values).not.toContain('outer');
    expect(values).toContain('other');
    fireEvent.change(select, { target: { value: 'other' } });
    fireEvent.click(within(inner).getByTestId('group-nested-add'));
    fireEvent.click(within(inner).getByTestId('group-save'));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({
      name: 'inner', nested: [{ name: 'other', weight: 1 }],
    })));
  });

  it('edits a manual pick, affinity, account/key scope and turn rules in one save', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([
      connection(),
      connection({ id: 'pc_b', provider_id: 'brook', display_name: 'Brook' }),
    ]);
    vi.mocked(api.groups).mockResolvedValue([{
      name: 'hand', description: null, strategy: 'order',
      members: [
        { source_id: 'pc_a', model: 'model-a', weight: 1 },
        { source_id: 'pc_b', model: 'model-b', weight: 1 },
      ],
      enabled: true, position: 0, patterns: [],
    }]);
    const save = vi.spyOn(api, 'saveGroup').mockResolvedValue({
      name: 'hand', description: null, strategy: 'manual', members: [],
      enabled: true, position: 0, patterns: [],
    });
    mount();
    const row = await screen.findByTestId('group-hand');
    fireEvent.click(within(row).getByTestId('group-head-hand'));
    fireEvent.change(within(row).getByTestId('group-strategy-hand'), { target: { value: 'manual' } });
    // Switching to manual picks the first member; choose the second instead.
    fireEvent.change(within(row).getByTestId('group-manual-pick'), { target: { value: '1' } });
    fireEvent.change(within(row).getByTestId('group-affinity'), { target: { value: 'session' } });
    fireEvent.click(within(row).getByTestId('group-account-pc_b'));
    fireEvent.click(await within(row).findByTestId('group-key-key_1'));
    fireEvent.click(within(row).getByTestId('group-rule-add'));
    fireEvent.change(within(row).getByTestId('group-rule-tokens-0'), { target: { value: '120' } });
    fireEvent.change(within(row).getByTestId('group-rule-target-add-0'), { target: { value: '1' } });
    fireEvent.click(within(row).getByTestId('group-save'));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({
      name: 'hand',
      strategy: 'manual',
      picked: { source_id: 'pc_b', model: 'model-b' },
      affinity: 'session',
      accounts: ['pc_b'],
      keys: ['key_1'],
      rules: [{
        min_tokens: 120, images: false, effort: null, agents: [],
        targets: [
          { source_id: 'pc_a', model: 'model-a' },
          { source_id: 'pc_b', model: 'model-b' },
        ],
      }],
    })));
  });

  it('offers a fast-mode tier per member and saves only the non-standard ones', async () => {
    vi.mocked(api.groups).mockResolvedValue([{
      name: 'hand', description: null, strategy: 'order',
      members: [
        { source_id: 'pc_a', model: 'model-a', weight: 1 },
        { source_id: 'pc_b', model: 'model-b', weight: 1 },
      ],
      enabled: true, position: 0, patterns: [], tiers: [],
    }]);
    const save = vi.spyOn(api, 'saveGroup').mockResolvedValue({
      name: 'hand', description: null, strategy: 'order', members: [],
      enabled: true, position: 0, patterns: [], tiers: [],
    });
    mount();
    const row = await screen.findByTestId('group-hand');
    fireEvent.click(within(row).getByTestId('group-head-hand'));
    const first = within(row).getByTestId('group-tier-0') as HTMLSelectElement;
    expect([...first.options].map(option => option.value)).toEqual(['standard', 'fast', 'ultrafast']);
    expect(first.value).toBe('standard');
    fireEvent.change(first, { target: { value: 'fast' } });
    fireEvent.change(within(row).getByTestId('group-tier-1'), { target: { value: 'ultrafast' } });
    fireEvent.click(within(row).getByTestId('group-save'));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({
      name: 'hand',
      tiers: [
        { source_id: 'pc_a', model: 'model-a', tier: 'fast' },
        { source_id: 'pc_b', model: 'model-b', tier: 'ultrafast' },
      ],
    })));
  });

  it('shows the stored tiers in the editor and drops one set back to standard', async () => {
    vi.mocked(api.groups).mockResolvedValue([{
      name: 'hand', description: null, strategy: 'order',
      members: [{ source_id: 'pc_a', model: 'model-a', weight: 1 }],
      enabled: true, position: 0, patterns: [],
      tiers: [{ source_id: 'pc_a', model: 'model-a', tier: 'fast' }],
    }]);
    const save = vi.spyOn(api, 'saveGroup').mockResolvedValue({
      name: 'hand', description: null, strategy: 'order', members: [],
      enabled: true, position: 0, patterns: [], tiers: [],
    });
    mount();
    const row = await screen.findByTestId('group-hand');
    fireEvent.click(within(row).getByTestId('group-head-hand'));
    const select = within(row).getByTestId('group-tier-0') as HTMLSelectElement;
    expect(select.value).toBe('fast');
    fireEvent.change(select, { target: { value: 'standard' } });
    fireEvent.click(within(row).getByTestId('group-save'));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({
      name: 'hand',
      tiers: [],
    })));
  });

  it('offers the turn affinity mode and saves it', async () => {
    vi.mocked(api.groups).mockResolvedValue([{
      name: 'hand', description: null, strategy: 'rotate',
      members: [{ source_id: 'pc_a', model: 'model-a', weight: 1 }],
      enabled: true, position: 0, patterns: [],
    }]);
    const save = vi.spyOn(api, 'saveGroup').mockResolvedValue({
      name: 'hand', description: null, strategy: 'rotate',
      members: [{ source_id: 'pc_a', model: 'model-a', weight: 1 }],
      enabled: true, position: 0, patterns: [],
      affinity: 'turn',
    });
    mount();
    const row = await screen.findByTestId('group-hand');
    fireEvent.click(within(row).getByTestId('group-head-hand'));
    const select = within(row).getByTestId('group-affinity') as HTMLSelectElement;
    const values = [...select.options].map(option => option.value);
    expect(values).toEqual(['off', 'session', 'turn', 'auto', 'strict']);
    fireEvent.change(select, { target: { value: 'turn' } });
    fireEvent.click(within(row).getByTestId('group-save'));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({
      name: 'hand',
      affinity: 'turn',
    })));
  });

  it('reorders the members of a group by dragging one onto another', async () => {
    vi.mocked(api.groups).mockResolvedValue([{
      name: 'hand', description: null, strategy: 'order',
      members: [
        { source_id: 'pc_a', model: 'model-a', weight: 1 },
        { source_id: 'pc_b', model: 'model-b', weight: 1 },
      ],
      enabled: true, position: 0, patterns: [],
    }]);
    const save = vi.spyOn(api, 'saveGroup').mockResolvedValue({
      name: 'hand', description: null, strategy: 'order',
      members: [
        { source_id: 'pc_b', model: 'model-b', weight: 1 },
        { source_id: 'pc_a', model: 'model-a', weight: 1 },
      ],
      enabled: true, position: 0, patterns: [],
    });
    mount();
    const row = await screen.findByTestId('group-hand');
    fireEvent.click(within(row).getByTestId('group-head-hand'));
    const dataTransfer = { setData: vi.fn(), effectAllowed: '' };
    fireEvent.dragStart(within(row).getByTestId('group-member-grip-0'), { dataTransfer });
    // The handlers read the index from state, so the drop runs on a later task.
    await Promise.resolve();
    fireEvent.dragOver(within(row).getByTestId('group-member-grip-1'), { dataTransfer });
    fireEvent.drop(within(row).getByTestId('group-member-grip-1'), { dataTransfer });
    fireEvent.click(within(row).getByTestId('group-save'));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({
      name: 'hand',
      members: [
        { source_id: 'pc_b', model: 'model-b', weight: 1, enabled: true },
        { source_id: 'pc_a', model: 'model-a', weight: 1, enabled: true },
      ],
    })));
    // The drag must not leak to the group list: dropping a member is not a
    // request to reorder the groups themselves.
    expect(vi.mocked(api.orderGroups)).not.toHaveBeenCalled();
  });

  it('turns a found group into a draft in the order its members were dropped', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([
      connection(),
      connection({ id: 'pc_b', provider_id: 'other', display_name: 'Other' }),
    ]);
    vi.mocked(api.foundGroups).mockResolvedValue({
      on: true,
      groups: [{
        name: 'auto-glm-5.3', model: 'glm-5.3', ref: 'group/auto-glm-5.3', providers: 2,
        members: [
          { source_id: 'pc_a', model: 'glm-5.3', display_name: 'River', provider_id: 'river' },
          { source_id: 'pc_b', model: 'glm-5.3', display_name: 'Other', provider_id: 'other' },
        ],
      }],
    });
    mount();
    const row = await screen.findByTestId('found-group-auto-glm-5.3');
    fireEvent.click(within(row).getByTestId('found-head-auto-glm-5.3'));
    const dataTransfer = { setData: vi.fn(), effectAllowed: '' };
    fireEvent.dragStart(within(row).getByTestId('found-member-grip-auto-glm-5.3-1'), { dataTransfer });
    await Promise.resolve();
    fireEvent.dragOver(within(row).getByTestId('found-member-grip-auto-glm-5.3-0'), { dataTransfer });
    fireEvent.drop(within(row).getByTestId('found-member-grip-auto-glm-5.3-0'), { dataTransfer });

    const draft = await screen.findByTestId('group-draft');
    const rows = [...draft.querySelectorAll('.group-members li')];
    expect(rows.length).toBe(2);
    // Both members serve the same model, so the connection name is what tells
    // the new order apart.
    expect(rows[0].textContent).toContain('Other');
    expect(rows[1].textContent).toContain('River');
    expect(screen.getByTestId('group-notice').textContent).toContain('草稿');
  });
});
