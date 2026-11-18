// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider, focusManager } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { ModelSelection } from '../src/components/Verification';
import { SourceForm } from '../src/pages/sources/SourceForm';
import { SourceCard } from '../src/pages/sources/SourceCard';
import { api, sourceInput } from '../src/lib/api';
import { hasActiveVerification, useVerification } from '../src/lib/queries';
import { modelStatus, validVerificationSelection } from '../src/lib/verification';
import { en } from '../src/i18n/en';
import { zh } from '../src/i18n/zh';
import type { Source, VerificationState } from '../src/lib/types';
const source: Source = { id: 'one', name: 'API', base_url: 'https://example.com/v1', auth_kind: 'none', plugin_id: 'openai-compatible', enabled: true, allow_private: false, is_demo: false, models: ['a', 'b'], has_secret: false, status: 'untested', last_error: null, updated_at: 0 };
const state: VerificationState = { settings: { enabled: false, models: [] }, revision: 2, checks: [], batches: [], automatic_attempts_today: 0, daily_limit: 20 };
function mount(ui: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider>{ui}</PreferencesProvider></QueryClientProvider>);
}
beforeEach(() => {
  HTMLDialogElement.prototype.showModal = function () { this.setAttribute('open', ''); };
  HTMLDialogElement.prototype.close = function () { this.removeAttribute('open'); };
  Object.defineProperty(window, 'localStorage', { configurable: true, value: { getItem: () => null, setItem: vi.fn() } });
  vi.spyOn(api, 'verification').mockResolvedValue(state);
  vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [{ id: 'openai-compatible', name: 'OpenAI compatible', version: '1', api_version: 1, adapter_kind: 'openai_compatible', description: null, chat: true, streaming: true, tool_calling: true, embeddings: false, vision: false, built_in: true, manifest: null }], skipped: [] });
});
afterEach(() => { cleanup(); focusManager.setFocused(undefined); vi.restoreAllMocks(); vi.useRealTimers(); vi.unstubAllGlobals(); });
it('renames display dictionaries only', () => {
  expect(en.sources).toBe('Sources'); expect(zh.sources).toBe('上游源');
  expect(Object.values(en).join(' ')).not.toMatch(/playground|workbench/i);
  expect(Object.values(zh).join(' ')).not.toContain('调试台');
});
it('limits explicit selections and marks old revisions stale', () => {
  const models = Array.from({ length: 21 }, (_, index) => `m${index}`);
  expect(validVerificationSelection(models.slice(0, 20), models)).toBe(true);
  expect(validVerificationSelection(models, models)).toBe(false);
  expect(validVerificationSelection(['outside'], models)).toBe(false);
  expect(validVerificationSelection([], models)).toBe(false);
  mount(<ModelSelection models={models} selected={models.slice(0, 20)} onChange={vi.fn()} />);
  expect(screen.queryByRole('button', { name: '全选（最多 20 个）' })).toBeNull();
  expect((screen.getByRole('checkbox', { name: 'm20' }) as HTMLInputElement).disabled).toBe(true);
  expect(modelStatus({ ...state, checks: [{ source_id: 'one', model: 'a', revision: 1, status: 'available', checked_at: 0, duration_ms: 10, request_id: 'r', error_code: null }] }, 'a')).toBe('stale');
});
it('defaults automatic verification off, discloses charges, and saves explicit opt-in', async () => {
  const save = vi.spyOn(api, 'saveSource').mockResolvedValue(source);
  mount(<SourceForm onSaved={vi.fn()} onClose={vi.fn()} />);
  await screen.findByRole('option', { name: 'OpenAI compatible · openai-compatible' });
  const automatic = screen.getByRole('checkbox', { name: '添加或同步此上游后自动验证所选模型' }) as HTMLInputElement;
  expect(automatic.checked).toBe(false); expect(screen.getByText(/默认关闭。每个所选模型/)).toBeTruthy();
  fireEvent.change(screen.getByTestId('source-name'), { target: { value: 'New API' } });
  fireEvent.change(screen.getByTestId('source-url'), { target: { value: source.base_url } });
  // `openai-compatible` declares an optional key, so leaving it blank is the
  // keyless path; the derived auth kind follows, with no selector to flip.
  fireEvent.change(screen.getByTestId('source-models'), { target: { value: 'a\nb' } });
  fireEvent.click(automatic); fireEvent.submit(screen.getByTestId('source-form'));
  expect(save).not.toHaveBeenCalled(); expect(screen.getByRole('alert').textContent).toContain('1–20');
  fireEvent.click(screen.getByRole('checkbox', { name: 'a' })); fireEvent.submit(screen.getByTestId('source-form'));
  await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({ verification: { enabled: true, models: ['a'] } }), undefined));
});
it('retains optional settings through toggles without extending Source DTO', () => {
  expect(sourceInput(source, false)).not.toHaveProperty('verification');
  expect(sourceInput(source, false, { enabled: true, models: ['a'] }).verification).toEqual({ enabled: true, models: ['a'] });
});
it('polls only GET while jobs are active and stops after completion, even without browser focus', async () => {
  vi.useFakeTimers();
  focusManager.setFocused(false);
  const active = { ...state, batches: [{ id: 'batch', source_id: 'one', trigger: 'manual', status: 'running', total: 1, queued: 0, running: 1, completed: 0, cancelled: 0, created_at: 0, jobs: [] }] };
  vi.mocked(api.verification).mockResolvedValueOnce(active).mockResolvedValue(state);
  const probe = vi.spyOn(api, 'testSource'); const batch = vi.spyOn(api, 'verifyModels');
  function Observe() { const query = useVerification('one'); return <span>{query.data?.batches.length ?? 'pending'}</span>; }
  mount(<Observe />);
  await act(async () => { await vi.advanceTimersByTimeAsync(20); });
  expect(hasActiveVerification(active)).toBe(true);
  await act(async () => { await vi.advanceTimersByTimeAsync(1100); });
  expect(api.verification).toHaveBeenCalledTimes(2);
  await act(async () => { await vi.advanceTimersByTimeAsync(4000); });
  expect(api.verification).toHaveBeenCalledTimes(2); expect(probe).not.toHaveBeenCalled(); expect(batch).not.toHaveBeenCalled();
});
it('keeps source probes disabled for a disabled source', () => {
  mount(<SourceCard source={{ ...source, enabled: false }} onEdit={vi.fn()} />);
  expect((screen.getByRole('button', { name: '测试连接' }) as HTMLButtonElement).disabled).toBe(true);
  expect((screen.getByRole('button', { name: '验证所选模型' }) as HTMLButtonElement).disabled).toBe(true);
});
it('loads existing opt-in settings and prevents automatic demo opt-in', async () => {
  vi.mocked(api.verification).mockResolvedValue({ ...state, settings: { enabled: true, models: ['b'] } });
  mount(<SourceForm source={source} onSaved={vi.fn()} onClose={vi.fn()} />);
  await waitFor(() => expect((screen.getByRole('checkbox', { name: '添加或同步此上游后自动验证所选模型' }) as HTMLInputElement).checked).toBe(true));
  expect((screen.getByRole('checkbox', { name: 'b' }) as HTMLInputElement).checked).toBe(true);
  cleanup(); mount(<SourceForm source={{ ...source, is_demo: true }} onSaved={vi.fn()} onClose={vi.fn()} />);
  const checkbox = screen.getByRole('checkbox', { name: '添加或同步此上游后自动验证所选模型' }) as HTMLInputElement;
  expect(checkbox.disabled).toBe(true); expect(checkbox.checked).toBe(false);
});
it('requires explicit cost confirmation for manual batches and stops active work', async () => {
  const verify = vi.spyOn(api, 'verifyModels').mockResolvedValue(null);
  const stop = vi.spyOn(api, 'stopVerification').mockResolvedValue({ cancelled: 1 });
  const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
  vi.mocked(api.verification).mockResolvedValue({ ...state, batches: [{ id: 'batch', source_id: 'one', trigger: 'manual', status: 'running', total: 2, queued: 1, running: 1, completed: 0, cancelled: 0, created_at: 0, jobs: [] }] });
  mount(<SourceCard source={source} onEdit={vi.fn()} />);
  fireEvent.click(screen.getByRole('checkbox', { name: 'a' }));
  fireEvent.click(screen.getByRole('button', { name: '验证所选模型' }));
  expect(confirm).toHaveBeenCalledWith(expect.stringContaining('可能产生上游费用')); expect(verify).not.toHaveBeenCalled();
  confirm.mockReturnValue(true); fireEvent.click(screen.getByRole('button', { name: '验证所选模型' }));
  await waitFor(() => expect(verify).toHaveBeenCalledWith('one', ['a']));
  await waitFor(() => expect((screen.getByRole('button', { name: '停止验证' }) as HTMLButtonElement).disabled).toBe(false));
  expect(screen.getByText(/已完成 0\/2/)).toBeTruthy(); fireEvent.click(screen.getByRole('button', { name: '停止验证' }));
  await waitFor(() => expect(stop).toHaveBeenCalledWith('one'));
});
it('reports endpoint reachability separately from model verification', async () => {
  const probe = vi.spyOn(api, 'probeSource').mockResolvedValue({
    reachable: true, auth: 'ok', models_endpoint: 'ok', model_count: 3, duration_ms: 42,
    error_code: null, status_applied: true,
  });
  mount(<SourceCard source={source} onEdit={vi.fn()} />);
  fireEvent.click(screen.getByTestId('source-probe-one'));
  const ok = await screen.findByTestId('endpoint-result-one');
  expect(ok.textContent).toContain('网络可达');
  expect(ok.textContent).toContain('认证通过');
  expect(ok.textContent).toContain('3');
  expect(ok.textContent).toContain('42');
  // Reachability must never be presented as a model verdict.
  expect(screen.queryByText('连接验证成功')).toBeNull();
  expect(probe).toHaveBeenCalledWith('one');
  cleanup();

  probe.mockResolvedValue({
    reachable: true, auth: 'rejected', models_endpoint: 'untested', model_count: 0,
    duration_ms: 12, error_code: 'upstream_authentication_failed', status_applied: true,
  });
  mount(<SourceCard source={source} onEdit={vi.fn()} />);
  fireEvent.click(screen.getByTestId('source-probe-one'));
  const bad = await screen.findByTestId('endpoint-result-one');
  expect(bad.className).toContain('notice-error');
  expect(bad.textContent).toContain('认证被拒');
  expect(bad.textContent).toContain('端点检测未通过');
  cleanup();

  // A lost race must not silently swallow the probe result.
  probe.mockResolvedValue({
    reachable: true, auth: 'ok', models_endpoint: 'ok', model_count: 1, duration_ms: 5,
    error_code: null, status_applied: false,
  });
  mount(<SourceCard source={source} onEdit={vi.fn()} />);
  fireEvent.click(screen.getByTestId('source-probe-one'));
  const stale = await screen.findByTestId('endpoint-result-one');
  expect(stale.textContent).toContain('未能写入来源状态');
});
it('shows direct failed probe result without a success claim and permits simulated manual batches', async () => {
  vi.spyOn(window, 'confirm').mockReturnValue(true);
  vi.spyOn(api, 'testSource').mockResolvedValue({ status: 'unavailable', model: 'a', request_id: 'probe-id', applied: false });
  mount(<SourceCard source={source} onEdit={vi.fn()} />);
  fireEvent.click(screen.getByRole('button', { name: '测试连接' }));
  await screen.findByText('探测完成：不可用'); expect(screen.getByText(/本次结果未应用/)).toBeTruthy(); expect(screen.queryByText('连接验证成功')).toBeNull();
  cleanup();
  const verify = vi.spyOn(api, 'verifyModels').mockResolvedValue(null);
  mount(<SourceCard source={{ ...source, is_demo: true }} onEdit={vi.fn()} />);
  expect(screen.getAllByText('模拟结果').length).toBe(2);
  fireEvent.click(screen.getByRole('checkbox', { name: 'a' })); fireEvent.click(screen.getByRole('button', { name: '验证所选模型' }));
  await waitFor(() => expect(verify).toHaveBeenCalledWith('one', ['a']));
});
it('encodes API routes and uses POST only for explicit manual actions', async () => {
  const fetchMock = vi.fn().mockResolvedValue({ ok: true, status: 200, json: async () => state }); vi.stubGlobal('fetch', fetchMock);
  vi.mocked(api.verification).mockRestore();
  await api.verification('a/b'); await api.verifyModels('a/b', ['a']); await api.stopVerification('a/b', 'batch');
  expect(fetchMock.mock.calls[0][0]).toBe('/api/v1/sources/a%2Fb/verification');
  expect(fetchMock.mock.calls[0][1].method).toBeUndefined();
  expect(fetchMock.mock.calls[1][1]).toMatchObject({ method: 'POST', body: JSON.stringify({ models: ['a'] }) });
  expect(fetchMock.mock.calls[2][1].body).toBe(JSON.stringify({ batch_id: 'batch' }));
});
