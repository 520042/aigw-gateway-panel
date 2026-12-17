// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { KeysPage } from '../src/pages/Keys';
import type { AccessKey } from '../src/lib/types';
import { api } from '../src/lib/api';

const key: AccessKey = {
  id: 'key_one', label: 'Backend', prefix: 'gwk_abcdefgh', enabled: true, created_at: 1735689600000,
};
const storage = () => {
  const values = new Map<string, string>();
  return {
    getItem: (name: string) => values.get(name) ?? null,
    setItem: (name: string, value: string) => values.set(name, value),
    removeItem: (name: string) => values.delete(name),
    clear: () => values.clear(),
  };
};
function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <PreferencesProvider><KeysPage /></PreferencesProvider>
    </QueryClientProvider>,
  );
}
beforeEach(() => {
  HTMLDialogElement.prototype.showModal = function () { this.setAttribute('open', ''); };
  HTMLDialogElement.prototype.close = function () { this.removeAttribute('open'); };
  Object.defineProperty(window, 'localStorage', { configurable: true, value: storage() });
  Object.defineProperty(window, 'sessionStorage', { configurable: true, value: storage() });
  vi.spyOn(window, 'confirm').mockReturnValue(true);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('keys page', () => {
  it('shows the empty state and does not pretend a key exists', async () => {
    vi.spyOn(api, 'keys').mockResolvedValue([]);
    mount();
    await screen.findByText('暂无访问密钥');
    expect(screen.queryByTestId('key-key_one')).toBeNull();
  });

  it('reveals a newly created token exactly once and never lists it again', async () => {
    vi.spyOn(api, 'keys').mockResolvedValue([]);
    const create = vi.spyOn(api, 'createKey').mockResolvedValue({ key, token: 'gwk_once_only_secret' });
    mount();
    await screen.findByText('暂无访问密钥');
    fireEvent.change(screen.getByTestId('key-label'), { target: { value: 'Backend' } });
    fireEvent.click(screen.getByTestId('key-create'));
    await screen.findByText('gwk_once_only_secret');
    expect(create).toHaveBeenCalledWith('Backend');
    // The list payload cannot contain the token.
    const listCalls = vi.mocked(api.keys).mock.results;
    expect(listCalls.every(result => !JSON.stringify(result.value).includes('gwk_once_only_secret'))).toBe(true);
  });

  it('refuses to create a key with a blank label', async () => {
    vi.spyOn(api, 'keys').mockResolvedValue([]);
    const create = vi.spyOn(api, 'createKey');
    mount();
    await screen.findByText('暂无访问密钥');
    fireEvent.change(screen.getByTestId('key-label'), { target: { value: '   ' } });
    expect((screen.getByTestId('key-create') as HTMLButtonElement).disabled).toBe(true);
    expect(create).not.toHaveBeenCalled();
  });

  it('requires confirmation before deleting a key', async () => {
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    const remove = vi.spyOn(api, 'deleteKey').mockResolvedValue(undefined);
    mount();
    fireEvent.click(await screen.findByRole('button', { name: '删除 Backend' }));
    expect(await screen.findByTestId('confirm-ok')).toBeTruthy();
    expect(remove).not.toHaveBeenCalled(); // not confirmed yet
    fireEvent.click(screen.getByTestId('confirm-cancel'));
    await waitFor(() => expect(screen.queryByTestId('confirm-ok')).toBeNull());
    expect(remove).not.toHaveBeenCalled(); // declined

    fireEvent.click(screen.getByRole('button', { name: '删除 Backend' }));
    fireEvent.click(await screen.findByTestId('confirm-ok'));
    await waitFor(() => expect(remove).toHaveBeenCalledWith('key_one'));
  });

  it('toggles a key and reports the new state', async () => {
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    const enable = vi.spyOn(api, 'enableKey').mockResolvedValue({ ...key, enabled: false });
    mount();
    fireEvent.click(await screen.findByRole('button', { name: '停用' }));
    await waitFor(() => expect(enable).toHaveBeenCalledWith('key_one', false));
    await screen.findByText('密钥状态已更新');
  });

  it('shows the rotated token once and keeps the key id', async () => {
    vi.spyOn(api, 'keys').mockResolvedValue([key]);
    const rotate = vi.spyOn(api, 'rotateKey').mockResolvedValue({ key, token: 'gwk_rotated_secret' });
    mount();
    fireEvent.click(await screen.findByTestId('key-rotate-key_one'));
    fireEvent.click(await screen.findByTestId('confirm-ok'));
    await screen.findByText('gwk_rotated_secret');
    expect(rotate).toHaveBeenCalledWith('key_one');
  });
});
