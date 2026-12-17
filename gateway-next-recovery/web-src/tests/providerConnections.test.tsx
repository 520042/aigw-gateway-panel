// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { ProvidersPage } from '../src/pages/Providers';
import { api } from '../src/lib/api';
import type { ConnectionUsage, ProviderConnection } from '../src/lib/types';

const connection = (overrides: Partial<ProviderConnection> = {}): ProviderConnection => ({
  id: 'pc_a', provider_id: 'river', display_name: 'River', site: 'river.example',
  implementation_kind: 'first_party', implementation_id: 'openai-compatible',
  package_name: null, package_version: null, package_sha256: null,
  execution_fingerprint: null, base_url: 'https://river.example/v1', allow_private: false,
  auth_kind: 'api_key', credential_ref: 'sub_river',
  capabilities: ['chat', 'models'], enabled: true, checkin_enabled: true, status: 'ready', last_error: null,
  revision: 1, created_at: 1, updated_at: 1, ...overrides,
});

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider><ProvidersPage /></PreferencesProvider></QueryClientProvider>);
}

beforeEach(() => {
  const values = new Map<string, string>();
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: { getItem: (k: string) => values.get(k) ?? null, setItem: (k: string, v: string) => { values.set(k, v); }, removeItem: (k: string) => { values.delete(k); }, clear: () => values.clear() },
  });
  vi.spyOn(window, 'confirm').mockReturnValue(true);
  vi.spyOn(api, 'providerConnections').mockResolvedValue([]);
  vi.spyOn(api, 'providerConnectionSummary').mockResolvedValue({ connections: [] });
  vi.spyOn(api, 'subscriptions').mockResolvedValue([]);
  vi.spyOn(api, 'marketPackages').mockResolvedValue({ packages: [], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } });
  vi.spyOn(api, 'retirementPreview').mockResolvedValue({
    legacy_present: false,
    legacy: { sources: 0, enabled_sources: 0, source_models: 0, source_accounts: 0, source_account_models: 0, source_adjustments: 0, verification_batches: 0, aliases: 0, alias_legacy_targets: 0, group_legacy_members: 0, free_legacy_members: 0, requests: 0 },
    connections: { total: 0, enabled: 0, with_credential: 0, models: 0 },
    accounts: { total: 0, bound_to_connections: 0, bound_to_legacy_sources: 0 },
  });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('providers workspace', () => {
  it('summarizes retained legacy rows without offering an old-page link', async () => {
    vi.mocked(api.retirementPreview).mockResolvedValue({
      legacy_present: true,
      legacy: { sources: 11, enabled_sources: 10, source_models: 669, source_accounts: 13, source_account_models: 0, source_adjustments: 0, verification_batches: 0, aliases: 3, alias_legacy_targets: 3, group_legacy_members: 573, free_legacy_members: 573, requests: 115 },
      connections: { total: 2, enabled: 2, with_credential: 2, models: 30 },
      accounts: { total: 20, bound_to_connections: 2, bound_to_legacy_sources: 13 },
    });
    mount();
    const panel = await screen.findByTestId('retirement-preview');
    expect(panel.textContent).toContain('旧接入源已退役');
    expect(panel.textContent).toContain('11 个旧来源');
    expect(panel.textContent).toContain('573 个分组成员');
    expect(panel.textContent).toContain('只显示数量');
    expect(within(panel).queryByRole('link')).toBeNull();
  });
  it('shows an empty state and opens the connection form', async () => {
    mount();
    expect(await screen.findByText('还没有 Provider 连接。安装原包或新建第一方实现后才会出现。')).toBeTruthy();
    fireEvent.click(screen.getByTestId('provider-new'));
    // The default entry is the catalogue picker; the raw form is one level down.
    expect(await screen.findByTestId('add-connection-drawer')).toBeTruthy();
    expect(screen.queryByTestId('provider-create')).toBeNull();
    fireEvent.click(screen.getByTestId('provider-advanced-toggle'));
    expect(screen.getByTestId('provider-create')).toBeTruthy();
  });

  it('creates a first-party connection with only the approved capabilities', async () => {
    const create = vi.spyOn(api, 'createProviderConnection').mockResolvedValue(connection());
    mount();
    fireEvent.click(await screen.findByTestId('provider-advanced-toggle'));
    fireEvent.change(screen.getByLabelText('Provider ID'), { target: { value: 'river' } });
    fireEvent.change(screen.getByLabelText('连接名称'), { target: { value: 'River' } });
    fireEvent.change(screen.getByLabelText('API 基础地址'), { target: { value: 'https://river.example/v1' } });
    fireEvent.change(screen.getByLabelText('认证方式'), { target: { value: 'api_key' } });
    fireEvent.click(screen.getByRole('checkbox', { name: 'chat' }));
    fireEvent.change(screen.getByLabelText('账号引用（可选）'), { target: { value: 'sub_river' } });
    fireEvent.click(screen.getByRole('checkbox', { name: '启用此连接' }));
    const form = screen.getByTestId('provider-create');
    fireEvent.click(within(form).getByRole('button', { name: '新建连接' }));
    await waitFor(() => expect(create).toHaveBeenCalled());
    const input = create.mock.calls[0][0];
    expect(input.provider_id).toBe('river');
    expect(input.implementation_kind).toBe('first_party');
    expect(input.capabilities).toEqual(['chat']);
    expect(input.enabled).toBe(true);
    expect(input.credential_ref).toBe('sub_river');
  });

  it('renders a connection, its approval set, and can disable it', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([connection()]);
    const update = vi.spyOn(api, 'updateProviderConnection').mockResolvedValue(connection({ enabled: false, status: 'disabled' }));
    mount();
    const card = await screen.findByTestId('connection-pc_a');
    expect(card.textContent).toContain('River');
    fireEvent.click(within(card).getByRole('checkbox', { name: /启用此连接/ }));
    await waitFor(() => expect(update).toHaveBeenCalledWith('pc_a', { enabled: false }));
  });

  it('shows the vendor free/rate words on a model row', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([connection()]);
    vi.spyOn(api, 'providerConnectionModels').mockResolvedValue([
      { model: 'm-free', display_name: null, owned_by: null, context_window: null,
        max_output_tokens: null, modalities: ['text'], reasoning: false, free: true, rate: 0,
        status: 'available', fetched_at: null, first_seen_at: 1, last_seen_at: 1 },
      { model: 'm-paid', display_name: null, owned_by: null, context_window: null,
        max_output_tokens: null, modalities: ['text'], reasoning: false, free: false, rate: 0.5,
        status: 'available', fetched_at: null, first_seen_at: 1, last_seen_at: 1 },
    ] as never);
    mount();
    fireEvent.click(await screen.findByTestId('connection-open-pc_a'));
    fireEvent.click(await screen.findByTestId('connection-tab-models-pc_a'));
    expect(await screen.findByText('m-free')).toBeTruthy();
    expect(screen.getByText('免费')).toBeTruthy();
    expect(screen.getByText('0.5× 额度')).toBeTruthy();
  });

  it('checks only the selected model and keeps results separate from directory status', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([connection()]);
    const rows = vi.spyOn(api, 'providerConnectionModels').mockResolvedValue(['one', 'two'].map(model => ({
      model, display_name: null, owned_by: null, context_window: null, max_output_tokens: null,
      modalities: ['text'], reasoning: false, free: false, status: 'available',
      fetched_at: 1, first_seen_at: 1, last_seen_at: 1,
    })));
    const check = vi.spyOn(api, 'checkProviderModel')
      .mockResolvedValueOnce({ model: 'two', outcome: 'failed', code: 'upstream_forbidden', duration_ms: 17, request_id: 'req_two' })
      .mockResolvedValueOnce({ model: 'one', outcome: 'available', code: null, duration_ms: 0, request_id: 'req_one' });
    mount();
    fireEvent.click(await screen.findByTestId('connection-open-pc_a'));
    const two = await screen.findByRole('button', { name: '检测模型 two' });
    expect(check).not.toHaveBeenCalled();
    fireEvent.click(two);
    expect(await screen.findByText(/本次检测失败 · 17 毫秒/)).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: '检测模型 one' }));
    expect(await screen.findByText(/收到有效文本 · 0 毫秒/)).toBeTruthy();
    expect(screen.getByText('upstream_forbidden')).toBeTruthy();
    expect(check.mock.calls).toEqual([['pc_a', 'two'], ['pc_a', 'one']]);
    expect(rows).toHaveBeenCalledTimes(1);
  });

  it('explains an empty package catalogue instead of asking for manual model IDs', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([connection({
      implementation_kind: 'package', implementation_id: null,
      package_name: '@magpie-community/demo', package_version: '1.0.0',
      package_sha256: 'a'.repeat(64), execution_fingerprint: 'fp1:fixture',
    })]);
    vi.spyOn(api, 'providerConnectionModels').mockResolvedValue([]);
    mount();
    fireEvent.click(await screen.findByTestId('connection-open-pc_a'));
    const panel = await screen.findByTestId('connection-models-panel-pc_a');
    expect(await within(panel).findByText(/原包提供/)).toBeTruthy();
    expect(within(panel).queryByText(/手动添加模型 ID/)).toBeNull();
  });

  it('paginates the connection drawer and searches the full model list', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([connection()]);
    const models = vi.spyOn(api, 'providerConnectionModels').mockResolvedValue(
      Array.from({ length: 82 }, (_, index) => ({
        model: `drawer-model-${index}`, display_name: null, owned_by: null, context_window: null,
        max_output_tokens: null, modalities: ['text'], reasoning: false, free: false,
        status: 'available', fetched_at: 1, first_seen_at: 1, last_seen_at: 1,
      })),
    );
    mount();
    fireEvent.click(await screen.findByTestId('connection-open-pc_a'));
    const panel = await screen.findByTestId('connection-models-panel-pc_a');
    expect(await within(panel).findAllByText(/^drawer-model-/)).toHaveLength(40);
    fireEvent.click(within(panel).getByRole('button', { name: '下一页' }));
    expect(within(panel).getByText('drawer-model-40')).toBeTruthy();
    fireEvent.change(within(panel).getByRole('textbox', { name: '搜索此连接的模型' }), {
      target: { value: 'drawer-model-81' },
    });
    expect(within(panel).getAllByText(/^drawer-model-/)).toHaveLength(1);
    expect(within(panel).getByText('drawer-model-81')).toBeTruthy();
    expect(models).toHaveBeenCalledTimes(1);
  });

  it('saves a pasted API key from the account tab and never shows it again', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([
      connection({ status: 'unconfigured', credential_ref: null, auth_kind: 'api_key' }),
    ]);
    const update = vi.spyOn(api, 'updateProviderConnection').mockResolvedValue(connection({ status: 'ready' }));
    mount();
    fireEvent.click(await screen.findByTestId('connection-account-open-pc_a'));
    const input = await screen.findByTestId('connection-key-pc_a');
    fireEvent.change(input, { target: { value: 'sk-runtime-generated-not-a-real-key' } });
    fireEvent.click(screen.getByRole('button', { name: '保存密钥' }));
    await waitFor(() => expect(update).toHaveBeenCalledWith('pc_a', {
      secret: 'sk-runtime-generated-not-a-real-key', auth_kind: 'api_key',
    }));
    // The field is cleared after saving; the console has no way to read it back.
    await waitFor(() => expect((screen.getByTestId('connection-key-pc_a') as HTMLInputElement).value).toBe(''));
  });

  it('does not offer a key form while an account is bound', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([connection()]);
    vi.mocked(api.subscriptions).mockResolvedValue([{
      id: 'sub_river', platform: 'claude_code', name: 'river-main', status: 'active',
      expires_at: null, last_refresh_at: null, last_refresh_error: null,
      linked_sources: 1, linked_source_ids: ['pc_a'], created_at: 1, updated_at: 1,
    }]);
    mount();
    fireEvent.click(await screen.findByTestId('connection-account-open-pc_a'));
    expect(screen.queryByTestId('connection-key-pc_a')).toBeNull();
    expect(screen.getByText('river-main')).toBeTruthy();
  });

  it("offers the installed package's own sign-in methods on the account tab", async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([connection({
      implementation_kind: 'package', implementation_id: null,
      package_name: 'demo-auth', package_version: '1.0.0',
      credential_ref: null, auth_kind: 'oauth', status: 'unconfigured',
    })]);
    vi.mocked(api.marketPackages).mockResolvedValue({
      packages: [{
        id: 'pkg_demo', package: 'demo-auth', version: '1.0.0', active: true,
        manifest: { provider_ids: ['river'], kind: 'provider' },
      }] as never,
      runtime: { supported: true, reason: '' },
    });
    vi.spyOn(api, 'marketPackageDetail').mockResolvedValue({
      id: 'pkg_demo', package: 'demo-auth', version: '1.0.0',
      providers_runtime: [{ id: 'river', name: 'River', export: 'P', methods: [{ type: 'oauth', label: 'Browser sign-in' }] }],
      methods_source: 'runtime',
      auth_methods: [], needs_node: true, readme: '',
    } as never);
    vi.spyOn(api, 'startPackageLogin').mockResolvedValue({
      login_id: 'l1', url: 'https://example.invalid/login', instructions: '', method: 'browser',
    } as never);
    vi.spyOn(api, 'pollPackageLogin').mockResolvedValue({ status: 'pending' } as never);
    mount();
    // The account is collapsed by default; expanding it happens in the card.
    expect(screen.queryByRole('button', { name: /Browser sign-in/ })).toBeNull();
    fireEvent.click(await screen.findByTestId('connection-account-open-pc_a'));
    const button = await screen.findByRole('button', { name: /Browser sign-in/ });
    expect(screen.queryByTestId('connection-detail')).toBeNull();
    fireEvent.click(button);
    expect(await screen.findByTestId('package-login-drawer')).toBeTruthy();
    expect(api.startPackageLogin).toHaveBeenCalledWith('pkg_demo', { provider_id: 'river', connection_id: 'pc_a', method_index: 0, inputs: {} });
  });

  const usage = (overrides: Partial<ConnectionUsage> = {}): ConnectionUsage => ({
    connection_id: 'pc_a', readable: true, read_at: null, provenance: 'none', plan: null,
    windows: [], error: null, summary: null, ...overrides,
  });

  it('says an unread allowance is unread, not empty', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([connection()]);
    vi.spyOn(api, 'connectionUsage').mockResolvedValue(usage());
    mount();
    fireEvent.click(await screen.findByTestId('connection-open-pc_a'));
    fireEvent.click(await screen.findByTestId('connection-tab-usage-pc_a'));
    expect(await screen.findByText(/还没有读取过/)).toBeTruthy();
    // "nothing left" and "we have not asked" must never look alike.
    expect(screen.queryByText(/额度已用完/)).toBeNull();
    expect(screen.queryByText(/没有已安装的包能读取/)).toBeNull();
  });

  it('says a connection with no reader has no reader', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([connection()]);
    vi.spyOn(api, 'connectionUsage').mockResolvedValue(usage({ readable: false }));
    mount();
    fireEvent.click(await screen.findByTestId('connection-open-pc_a'));
    fireEvent.click(await screen.findByTestId('connection-tab-usage-pc_a'));
    expect(await screen.findByText(/没有已安装的包能读取/)).toBeTruthy();
    expect(screen.queryByText(/还没有读取过/)).toBeNull();
  });

  it('renders a cached reading with where it came from and when', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([connection()]);
    vi.spyOn(api, 'connectionUsage').mockResolvedValue(usage({
      read_at: Date.now() - 60_000, provenance: 'borrowed:@magpie-community/river',
      windows: [{ name: 'Week', used: 40, unit: null, resetsAt: null, runsOutAt: null, balance: null, aside: false, credits: false, display: '40 / 100' }],
      summary: { known: true, spent: false, left_share: 0.6, expires_at: null, balance: null },
    }));
    mount();
    fireEvent.click(await screen.findByTestId('connection-open-pc_a'));
    fireEvent.click(await screen.findByTestId('connection-tab-usage-pc_a'));
    expect(await screen.findByText('40 / 100')).toBeTruthy();
    // A borrowed reading must name the package it borrowed, not claim to be native.
    expect(screen.getByText(/@magpie-community\/river/)).toBeTruthy();
  });

  it("shows the package's own buttons and runs one only on a click", async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([connection()]);
    vi.spyOn(api, 'connectionUsage').mockResolvedValue(usage({
      read_at: Date.now() - 60_000, provenance: 'package',
      windows: [{ name: 'Credits', used: 40, unit: null, resetsAt: null, runsOutAt: null, balance: null, aside: false, credits: false, display: '40 / 100' }],
      actions: [
        { id: 'top-up', label: 'Top up' },
        { id: 'use-reset', label: 'Use a reset', confirm: 'Uses one now.' },
      ],
      summary: { known: true, spent: false, left_share: 0.6, expires_at: null, balance: null },
    }));
    const run = vi.spyOn(api, 'connectionAction').mockResolvedValue({ ok: true, result: { message: 'reset used' } });
    const open = vi.spyOn(window, 'open').mockImplementation(() => null);
    mount();
    fireEvent.click(await screen.findByTestId('connection-open-pc_a'));
    fireEvent.click(await screen.findByTestId('connection-tab-usage-pc_a'));
    await screen.findByText('Top up');
    // No request until the operator presses the button, and the package's own
    // confirmation sentence is asked first.
    expect(run).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId('usage-action-pc_a-use-reset'));
    // In-app confirmation instead of window.confirm; nothing runs until accepted.
    expect(await screen.findByText('Uses one now.')).toBeTruthy();
    expect(run).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId('confirm-ok'));
    await waitFor(() => expect(run).toHaveBeenCalledWith('pc_a', 'use-reset'));
    expect(await screen.findByText('reset used')).toBeTruthy();
    // A url answer opens the vendor's page instead of printing it.
    run.mockResolvedValue({ ok: true, result: { url: 'https://example.invalid/billing' } });
    fireEvent.click(screen.getByTestId('usage-action-pc_a-top-up'));
    await waitFor(() => expect(open).toHaveBeenCalledWith('https://example.invalid/billing', '_blank', 'noopener'));
  });

  it('refreshing replaces the cached reading in place', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([connection()]);
    vi.spyOn(api, 'connectionUsage').mockResolvedValue(usage());
    const refresh = vi.spyOn(api, 'refreshConnectionUsage').mockResolvedValue(usage({
      read_at: 1_700_000_000_000, provenance: 'package',
      windows: [{ name: 'Credits', used: 10, unit: null, resetsAt: null, runsOutAt: null, balance: null, aside: false, credits: false, display: '10 / 100' }],
      summary: { known: true, spent: false, left_share: 0.9, expires_at: null, balance: null },
    }));
    mount();
    fireEvent.click(await screen.findByTestId('connection-open-pc_a'));
    fireEvent.click(await screen.findByTestId('connection-tab-usage-pc_a'));
    await screen.findByText(/还没有读取过/);
    fireEvent.click(screen.getByTestId('connection-usage-refresh-pc_a'));
    await waitFor(() => expect(refresh).toHaveBeenCalled());
    // The refresh answer is written into the same query, so the panel does not
    // keep showing the old empty state after a successful read.
    expect(await screen.findByText('10 / 100')).toBeTruthy();
  });

  it('explains why "Read now" did nothing when no reader exists', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([connection()]);
    vi.spyOn(api, 'connectionUsage').mockResolvedValue(usage({ readable: false }));
    const refresh = vi.spyOn(api, 'refreshConnectionUsage').mockResolvedValue(usage({ readable: false }));
    mount();
    fireEvent.click(await screen.findByTestId('connection-open-pc_a'));
    fireEvent.click(await screen.findByTestId('connection-tab-usage-pc_a'));
    await screen.findByText(/没有已安装的包能读取/);
    fireEvent.click(screen.getByTestId('connection-usage-refresh-pc_a'));
    const result = await screen.findByTestId('usage-refresh-result-pc_a');
    expect(result.textContent).toContain('没有已安装的包能读取');
    // Without a reader there is nothing to ask: show why instead of a round trip.
    expect(refresh).not.toHaveBeenCalled();
  });

  it('reports that a package connection produced no reading after Read now', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([connection()]);
    vi.spyOn(api, 'connectionUsage').mockResolvedValue(usage()); // readable: true, read_at: null, provenance: none
    vi.spyOn(api, 'refreshConnectionUsage').mockResolvedValue(usage());
    mount();
    fireEvent.click(await screen.findByTestId('connection-open-pc_a'));
    fireEvent.click(await screen.findByTestId('connection-tab-usage-pc_a'));
    await screen.findByText(/还没有读取过/);
    fireEvent.click(screen.getByTestId('connection-usage-refresh-pc_a'));
    const result = await screen.findByTestId('usage-refresh-result-pc_a');
    expect(result.textContent).toContain('没有上报用量');
  });

  it('says an enabled connection whose last call failed is not disabled', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([
      connection({ status: 'error', last_error: 'upstream_rate_limited' }),
    ]);
    mount();
    const card = await screen.findByTestId('connection-pc_a');
    // The old badge mapped every non-ready status to "Disabled", which
    // contradicted the enabled checkbox sitting next to it.
    expect(card.textContent).toContain('上次调用失败');
    expect(card.textContent).not.toContain('已停用');
    const hint = screen.getByTestId('connection-error-pc_a');
    expect(hint.getAttribute('title')).toContain('upstream_rate_limited');
  });

  it('gives each card one primary action, keeps the reason visible, and moves delete into More', async () => {
    vi.spyOn(api, 'syncProviderConnection').mockResolvedValue([]);
    vi.mocked(api.providerConnections).mockResolvedValue([
      connection({ id: 'pc_a', status: 'error', last_error: 'upstream_rate_limited' }),
      connection({ id: 'pc_b', enabled: false, status: 'disabled' }),
      connection({ id: 'pc_c', status: 'unconfigured', credential_ref: null, auth_kind: 'oauth' }),
      connection({ id: 'pc_d', status: 'ready', capabilities: ['chat'] }),
    ]);
    vi.mocked(api.providerConnectionSummary).mockResolvedValue({ connections: [
      { connection_id: 'pc_a', models: 3, last_synced_at: 1 },
      { connection_id: 'pc_b', models: 3, last_synced_at: 1 },
      { connection_id: 'pc_c', models: 3, last_synced_at: 1 },
      { connection_id: 'pc_d', models: 0, last_synced_at: null },
    ] });
    mount();
    // Error wins over login/sync: the reason is readable without a tooltip.
    const a = await screen.findByTestId('connection-pc_a');
    expect(within(a).getByTestId('connection-primary-reason-pc_a')).toBeTruthy();
    expect(within(a).getByTestId('connection-issue-pc_a').textContent).toContain('upstream_rate_limited');
    // The reason is readable text, not only a tooltip on a badge.
    expect(within(a).queryByTestId('connection-primary-signin-pc_a')).toBeNull();
    expect(within(a).queryByRole('button', { name: /删除/ })).toBeNull();
    // Disabled and needs-login cards get their own next step.
    expect(within(await screen.findByTestId('connection-pc_b')).getByTestId('connection-primary-disabled-pc_b')).toBeTruthy();
    expect(within(await screen.findByTestId('connection-pc_c')).getByTestId('connection-primary-signin-pc_c')).toBeTruthy();
    // A ready connection with an empty catalogue offers a sync, not a dead icon.
    const d = await screen.findByTestId('connection-pc_d');
    const sync = within(d).getByTestId('connection-primary-sync-pc_d');
    fireEvent.click(sync);
    await waitFor(() => expect(api.syncProviderConnection).toHaveBeenCalledWith('pc_d'));
    // Delete is reachable, but behind an explicit More button.
    const more = within(d).getByTestId('connection-more-pc_d');
    fireEvent.click(more);
    expect(await screen.findByTestId('connection-delete-pc_d')).toBeTruthy();
    // Escape closes the menu and returns focus to the trigger.
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.queryByTestId('provider-action-menu')).toBeNull();
    expect(document.activeElement).toBe(more);
  });

  it('warns when one provider has two implementations enabled at once', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([
      connection(),
      connection({ id: 'pc_b', implementation_kind: 'package', implementation_id: null,
        package_name: '@magpie-community/opencode-river-auth', package_version: '1.0.0' }),
    ]);
    mount();
    const warning = await screen.findByTestId('provider-split-warning');
    expect(warning.textContent).toContain('river');
  });

  it('does not warn when the same provider has two connections of one implementation', async () => {
    vi.mocked(api.providerConnections).mockResolvedValue([
      connection(),
      connection({ id: 'pc_b', site: 'second' }),
    ]);
    mount();
    await screen.findByTestId('connection-pc_a');
    expect(screen.queryByTestId('provider-split-warning')).toBeNull();
  });

  it('reports the sync result beside the button that caused it', async () => {
    // The page-level notice is above the fold; a click on a card near the bottom
    // looked like nothing happened even when the catalogue had refreshed.
    vi.mocked(api.providerConnections).mockResolvedValue([connection()]);
    const sync = vi.spyOn(api, 'syncProviderConnection').mockResolvedValue([
      { model: 'm1' }, { model: 'm2' },
    ] as never);
    mount();
    fireEvent.click(await screen.findByTestId('connection-open-pc_a'));
    fireEvent.click(await screen.findByTestId('connection-tab-models-pc_a'));
    fireEvent.click(screen.getByRole('button', { name: '同步模型' }));
    await waitFor(() => expect(sync).toHaveBeenCalledWith('pc_a'));
    const result = await screen.findByTestId('sync-result-pc_a');
    expect(result.textContent).toContain('已同步 2 个模型');
  });
});
