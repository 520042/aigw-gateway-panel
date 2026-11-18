// @vitest-environment jsdom
//
// Deleting a source is the one irreversible action in the console, and it sat
// behind a `window.confirm` with no test at all. The risk is not the happy path
// but the two ways it goes wrong: firing without asking, or firing when the
// operator declined. Both are covered here, along with the in-flight disable that
// stops a double click from issuing two deletes.
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { SourcesPage } from '../src/pages/Sources';
import { api } from '../src/lib/api';
import type { Source } from '../src/lib/types';

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function () { this.setAttribute('open', ''); };
  HTMLDialogElement.prototype.close = function () { this.removeAttribute('open'); };
});
beforeEach(() => {
  vi.spyOn(api, 'verification').mockResolvedValue({
    settings: { enabled: false, models: [] }, revision: 1, checks: [], batches: [],
    automatic_attempts_today: 0, daily_limit: 20,
  });
  vi.spyOn(api, 'plugins').mockResolvedValue({ plugins: [], skipped: [] });
  // The page now also renders the platform catalogue. Without a stub the real
  // fetch fails and its error banner becomes the only alert, hiding the delete
  // failure this test is about.
  vi.spyOn(api, 'providers').mockResolvedValue({ providers: [], skipped: [] });
  vi.spyOn(api, 'providerGroups').mockResolvedValue([]);
  const values = new Map<string, string>();
  const storage = {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => values.set(key, value),
    removeItem: (key: string) => values.delete(key),
    clear: () => values.clear(),
  };
  Object.defineProperty(window, 'localStorage', { configurable: true, value: storage });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

const source: Source = {
  id: 'one', name: 'Alpha API', base_url: 'https://alpha.example/v1', auth_kind: 'none',
  plugin_id: 'openai-compatible', enabled: true, allow_private: false, is_demo: false,
  models: ['model-a'], has_secret: false, status: 'untested', last_error: null, updated_at: 0,
};

function mount() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <PreferencesProvider><SourcesPage /></PreferencesProvider>
    </QueryClientProvider>,
  );
}

describe('deleting a source', () => {
  it('deletes only after the operator confirms, naming the source and the consequence', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([source]);
    const remove = vi.spyOn(api, 'deleteSource').mockResolvedValue(undefined);
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(true);
    mount();
    await screen.findByRole('heading', { name: 'Alpha API' });
    fireEvent.click(screen.getByRole('button', { name: '删除 Alpha API' }));
    // The prompt has to name what disappears, not just ask "are you sure".
    expect(confirm).toHaveBeenCalledTimes(1);
    expect(confirm.mock.calls[0][0]).toContain('Alpha API');
    expect(confirm.mock.calls[0][0]).toContain('不可撤销');
    await waitFor(() => expect(remove).toHaveBeenCalledWith('one'));
  });

  it('never calls the API when the operator declines', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([source]);
    const remove = vi.spyOn(api, 'deleteSource').mockResolvedValue(undefined);
    vi.spyOn(window, 'confirm').mockReturnValue(false);
    mount();
    await screen.findByRole('heading', { name: 'Alpha API' });
    fireEvent.click(screen.getByRole('button', { name: '删除 Alpha API' }));
    // A cancelled confirmation must leave the source untouched.
    await new Promise(resolve => setTimeout(resolve, 50));
    expect(remove).not.toHaveBeenCalled();
    expect(screen.getByRole('heading', { name: 'Alpha API' })).toBeTruthy();
  });

  it('does not let a second click issue a second delete while one is in flight', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([source]);
    let release: () => void = () => {};
    const pending = new Promise<void>(resolve => { release = resolve; });
    const remove = vi.spyOn(api, 'deleteSource').mockReturnValue(pending);
    vi.spyOn(window, 'confirm').mockReturnValue(true);
    mount();
    await screen.findByRole('heading', { name: 'Alpha API' });
    const button = screen.getByRole('button', { name: '删除 Alpha API' });
    fireEvent.click(button);
    // The card disables its actions while the mutation runs, so the second click
    // lands on a disabled control and cannot queue another destructive call.
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(true));
    fireEvent.click(button);
    release();
    await waitFor(() => expect(remove).toHaveBeenCalledTimes(1));
  });

  it('reports a failed delete instead of leaving the card looking healthy', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([source]);
    vi.spyOn(api, 'deleteSource').mockRejectedValue(new Error('boom'));
    vi.spyOn(window, 'confirm').mockReturnValue(true);
    mount();
    await screen.findByRole('heading', { name: 'Alpha API' });
    fireEvent.click(screen.getByRole('button', { name: '删除 Alpha API' }));
    // A silent failure would let the operator believe the upstream is gone.
    expect(await screen.findByRole('alert')).toBeTruthy();
    expect(screen.getByRole('heading', { name: 'Alpha API' })).toBeTruthy();
  });
});
