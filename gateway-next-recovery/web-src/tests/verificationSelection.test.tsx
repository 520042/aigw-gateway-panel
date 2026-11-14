// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { ModelSelection } from '../src/components/Verification';
import { SourceForm } from '../src/pages/sources/SourceForm';
import { api } from '../src/lib/api';
import { zh } from '../src/i18n/zh';
import type { Source, VerificationState } from '../src/lib/types';

const oldModels = Array.from({ length: 20 }, (_, i) => `old-${i}`);
const newModels = Array.from({ length: 21 }, (_, i) => `new-${i}`);
const source: Source = { id: 'selection-source', name: 'API', base_url: 'https://example.com/v1', auth_kind: 'none', plugin_id: 'openai-compatible', enabled: true, allow_private: false, is_demo: false, models: oldModels, has_secret: false, status: 'untested', last_error: null, updated_at: 0 };
const state: VerificationState = { settings: { enabled: true, models: oldModels }, revision: 1, checks: [], batches: [], automatic_attempts_today: 0, daily_limit: 20 };
const automaticName = '添加或同步此上游后自动验证所选模型';
function mount(ui: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  const catalog = { plugins: [{ id: 'openai-compatible', name: 'OpenAI compatible', version: '1', api_version: 1, adapter_kind: 'openai_compatible', description: null, chat: true, streaming: true, tool_calling: true, embeddings: false, vision: false, built_in: true, manifest: null }], skipped: [] };
  vi.spyOn(api, 'plugins').mockResolvedValue(catalog);
  client.setQueryData(['plugins'], catalog);
  return render(<QueryClientProvider client={client}><PreferencesProvider>{ui}</PreferencesProvider></QueryClientProvider>);
}
function countIs(count: number) {
  expect(screen.getByRole('group', { name: zh.verificationSelection.replace('{count}', String(count)) })).toBeTruthy();
}
function replaceModels(models: string[]) {
  fireEvent.change(screen.getByTestId('source-models'), { target: { value: models.join('\n') } });
}
beforeEach(() => {
  HTMLDialogElement.prototype.showModal = function () { this.setAttribute('open', ''); };
  HTMLDialogElement.prototype.close = function () { this.removeAttribute('open'); };
  Object.defineProperty(window, 'localStorage', { configurable: true, value: { getItem: () => null, setItem: vi.fn() } });
  vi.spyOn(api, 'verification').mockResolvedValue(state);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

it.each(['before', 'after'] as const)('reconciles models changed %s async settings load without losing opt-in', async timing => {
  let resolve!: (value: VerificationState) => void;
  vi.mocked(api.verification).mockReturnValue(new Promise<VerificationState>(done => { resolve = done; }));
  const save = vi.spyOn(api, 'saveSource').mockResolvedValue(source);
  mount(<SourceForm source={source} onClose={vi.fn()} onSaved={vi.fn()} />);
  if (timing === 'before') replaceModels(['old-1', 'new-model', 'new-model']);
  await act(async () => { resolve(state); });
  await waitFor(() => expect((screen.getByRole('checkbox', { name: automaticName }) as HTMLInputElement).checked).toBe(true));
  if (timing === 'after') replaceModels(['old-1', 'new-model', 'new-model']);
  countIs(1);
  expect((screen.getByRole('checkbox', { name: 'old-1' }) as HTMLInputElement).checked).toBe(true);
  expect(screen.getAllByRole('checkbox', { name: 'new-model' })).toHaveLength(1);
  expect(screen.getByText(/默认关闭。每个所选模型/)).toBeTruthy();
  // No verification toggle or selection interaction is needed to save the remaining selection.
  fireEvent.submit(screen.getByTestId('source-form'));
  await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({ models: ['old-1', 'new-model'], verification: { enabled: true, models: ['old-1'] } }), source.id));
});

it('replaces twenty selected models with twenty-one and lets the user choose new models', async () => {
  const save = vi.spyOn(api, 'saveSource').mockResolvedValue(source);
  mount(<SourceForm source={source} onClose={vi.fn()} onSaved={vi.fn()} />);
  await waitFor(() => expect((screen.getByRole('checkbox', { name: automaticName }) as HTMLInputElement).checked).toBe(true));
  countIs(20);
  replaceModels(newModels);
  countIs(0);
  fireEvent.submit(screen.getByTestId('source-form'));
  expect(save).not.toHaveBeenCalled();
  expect(screen.getByRole('alert').textContent).toContain('1–20');
  const first = screen.getByRole('checkbox', { name: 'new-0' }) as HTMLInputElement;
  expect(first.disabled).toBe(false);
  fireEvent.click(first);
  countIs(1);
  fireEvent.change(screen.getByTestId('modal-language-select'), { target: { value: 'en' } });
  fireEvent.click(screen.getByTestId('modal-theme-toggle'));
  expect((screen.getByRole('checkbox', { name: 'new-0' }) as HTMLInputElement).checked).toBe(true);
  fireEvent.submit(screen.getByTestId('source-form'));
  await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({ verification: { enabled: true, models: ['new-0'] } }), source.id));
});

it('does not save default disabled settings while existing settings are still loading', async () => {
  vi.mocked(api.verification).mockReturnValue(new Promise<VerificationState>(() => {}));
  const save = vi.spyOn(api, 'saveSource').mockResolvedValue(source);
  mount(<SourceForm source={source} onClose={vi.fn()} onSaved={vi.fn()} />);
  replaceModels(newModels);
  expect((screen.getByRole('checkbox', { name: automaticName }) as HTMLInputElement).disabled).toBe(true);
  fireEvent.submit(screen.getByTestId('source-form'));
  await waitFor(() => expect(save).toHaveBeenCalled());
  expect(save.mock.calls[0][0]).not.toHaveProperty('verification');
});

it('counts only unique available selections and emits reconciled changes in shared ModelSelection', () => {
  const change = vi.fn();
  mount(<ModelSelection models={['keep', ...newModels, 'keep']} selected={[...oldModels, 'keep', 'keep']} onChange={change} />);
  countIs(1);
  expect(screen.getAllByRole('checkbox', { name: 'keep' })).toHaveLength(1);
  expect((screen.getByRole('checkbox', { name: 'new-0' }) as HTMLInputElement).disabled).toBe(false);
  fireEvent.click(screen.getByRole('checkbox', { name: 'new-0' }));
  expect(change).toHaveBeenLastCalledWith(['keep', 'new-0']);
  fireEvent.click(screen.getByRole('checkbox', { name: 'keep' }));
  expect(change).toHaveBeenLastCalledWith([]);
});

it('deduplicates select-all and still enforces the twenty available model limit', () => {
  const change = vi.fn();
  mount(<ModelSelection models={['a', 'a', 'b']} selected={['absent']} onChange={change} />);
  countIs(0);
  fireEvent.click(screen.getByRole('button', { name: '全选（最多 20 个）' }));
  expect(change).toHaveBeenCalledWith(['a', 'b']);
  cleanup();
  mount(<ModelSelection models={newModels} selected={newModels.slice(0, 20)} onChange={change} />);
  countIs(20);
  expect((screen.getByRole('checkbox', { name: 'new-20' }) as HTMLInputElement).disabled).toBe(true);
});
