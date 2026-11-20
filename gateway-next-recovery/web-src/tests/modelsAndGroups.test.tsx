// @vitest-environment jsdom
//
// The models page answers three questions at once: which models a source serves,
// which adapter it uses, and which group those models can be called by. The
// adapter facts used to be their own page listing 39 adapters, which answered a
// question nobody has while operating a gateway.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { ModelsPage } from '../src/pages/Models';
import { api } from '../src/lib/api';
import type { Plugin, RouteGroup, Source, SubscriptionAccount } from '../src/lib/types';

const source = (overrides: Partial<Source> = {}): Source => ({
  id: 'src_a', name: 'Alpha', base_url: 'https://a.example/v1', auth_kind: 'none',
  plugin_id: 'relay-v2', enabled: true, allow_private: false, is_demo: false,
  models: ['hy3', 'glm-5.3'], has_secret: false, status: 'ok', last_error: null,
  updated_at: 0, ...overrides,
});

const plugin: Plugin = {
  id: 'relay-v2', version: '1.0.0', api_version: 1, name: 'Relay v2',
  description: null, adapter_kind: 'builtin', chat: true, embeddings: false,
  streaming: true, tool_calling: true, vision: false, built_in: true, manifest: null,
  category: 'chat', runnable: true, unavailable_reason: null,
  protocol_profile: { chat_path: '/v2/chat/completions', models_path: '/v2/models', auth_placement: 'cookie' },
} as Plugin;

const emptyGroups = (): RouteGroup[] => ([
  { name: 'auto', description: null, members: [] },
  { name: 'free', description: null, members: [] },
]);

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <PreferencesProvider><ModelsPage /></PreferencesProvider>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  const values = new Map<string, string>();
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: { getItem: (k: string) => values.get(k) ?? null, setItem: (k: string, v: string) => { values.set(k, v); }, removeItem: (k: string) => { values.delete(k); }, clear: () => values.clear() },
  });
  vi.spyOn(window, 'confirm').mockReturnValue(true);
  vi.spyOn(api, 'sources').mockResolvedValue([source()]);
  vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [plugin], skipped: [] });
  vi.spyOn(api, 'subscriptions').mockResolvedValue([] as SubscriptionAccount[]);
  vi.spyOn(api, 'groups').mockResolvedValue(emptyGroups());
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('models and groups', () => {
  it('lists both default groups, and says an empty one returns an error', async () => {
    mount();
    expect(await screen.findByTestId('group-auto')).toBeTruthy();
    expect(screen.getByTestId('group-free')).toBeTruthy();
    // An empty group is not silently useless: calling it answers GROUP_EMPTY, and
    // the page says so rather than looking merely unfinished.
    expect(within(screen.getByTestId('group-auto')).getByText(/GROUP_EMPTY/)).toBeTruthy();
  });

  it('shows the adapter facts inside the source they belong to', async () => {
    mount();
    // Folded by default: the facts are diagnostic, not the first thing to read.
    fireEvent.click(await screen.findByTestId('models-toggle-src_a'));
    const facts = await screen.findByTestId('adapter-facts-src_a');
    expect(facts.textContent).toContain('relay-v2');
    expect(facts.textContent).toContain('/v2/chat/completions');
    expect(facts.textContent).toContain('/v2/models');
    expect(facts.textContent).toContain('cookie');
  });

  it('shows each model with its group membership, or that it has none', async () => {
    vi.spyOn(api, 'groups').mockResolvedValue([
      { name: 'auto', description: null, members: [{ source_id: 'src_a', model: 'hy3' }] },
      { name: 'free', description: null, members: [] },
    ]);
    mount();
    fireEvent.click(await screen.findByTestId('models-toggle-src_a'));
    const assigned = await screen.findByTestId('model-src_a-hy3');
    // Position 1, because the order inside a group is the routing order.
    expect(assigned.textContent).toContain('auto');
    expect(assigned.textContent).toContain('1');
    const unassigned = screen.getByTestId('model-src_a-glm-5.3');
    expect(unassigned.textContent).toContain('未加入分组');
  });

  it('adds a model to a group by source then model, never by model name alone', async () => {
    const save = vi.spyOn(api, 'saveGroup').mockResolvedValue({ name: 'auto', description: null, members: [{ source_id: 'src_a', model: 'glm-5.3' }] });
    mount();
    const group = await screen.findByTestId('group-auto');
    // The source is chosen explicitly: the same model name can exist on several
    // sources, so "glm-5.3" on its own is ambiguous.
    fireEvent.change(within(group).getByLabelText('选择来源'), { target: { value: 'src_a' } });
    fireEvent.change(within(group).getByLabelText('选择模型'), { target: { value: 'glm-5.3' } });
    fireEvent.click(within(group).getByTestId('group-auto-add'));
    await waitFor(() => expect(save).toHaveBeenCalled());
    expect(save.mock.calls[0][0]).toMatchObject({
      name: 'auto',
      members: [{ source_id: 'src_a', model: 'glm-5.3' }],
    });
  });

  it('removing a member sends the remaining list, not a partial update', async () => {
    vi.spyOn(api, 'groups').mockResolvedValue([
      { name: 'auto', description: null, members: [{ source_id: 'src_a', model: 'hy3' }, { source_id: 'src_a', model: 'glm-5.3' }] },
    ]);
    const save = vi.spyOn(api, 'saveGroup').mockResolvedValue({ name: 'auto', description: null, members: [{ source_id: 'src_a', model: 'glm-5.3' }] });
    mount();
    fireEvent.click(await screen.findByTestId('group-auto-remove-0'));
    await waitFor(() => expect(save).toHaveBeenCalled());
    // The backend replaces the whole list; sending only the removal would leave an
    // empty group.
    expect(save.mock.calls[0][0].members).toEqual([{ source_id: 'src_a', model: 'glm-5.3' }]);
  });

  it('keeps account renewal folded, with its count visible', async () => {
    mount();
    const admin = await screen.findByTestId('account-admin');
    // The account panel was its own page and its empty state said it only managed
    // existing credentials; it is maintenance now, not the page's subject.
    expect(within(admin).queryByTestId('subscription-acc1')).toBeNull();
    expect(admin.textContent).toContain('订阅账号');
    fireEvent.click(within(admin).getByTestId('account-admin-toggle'));
    expect(within(admin).getByText(/此页只治理/)).toBeTruthy();
  });

  it('does not show a demo source as something to configure', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([source(), source({ id: 'demo-local', name: 'Local mock', is_demo: true })]);
    mount();
    await screen.findByTestId('models-source-src_a');
    // The mock is not an upstream; listing it invites grouping a fake model.
    expect(screen.queryByTestId('models-source-demo-local')).toBeNull();
  });
});
