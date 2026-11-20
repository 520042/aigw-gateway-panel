// @vitest-environment jsdom
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { SourcesPage } from '../src/pages/Sources';
import { SourceForm } from '../src/pages/sources/SourceForm';
import { ClientSetup } from '../src/pages/keys/ClientSetup';
import type { Source } from '../src/lib/types';
import { api } from '../src/lib/api';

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
const source: Source = { id: 'one', name: 'Alpha API', base_url: 'https://alpha.example/v1', auth_kind: 'none', plugin_id: 'openai-compatible', enabled: true, allow_private: false, is_demo: false, models: ['model-a'], has_secret: false, status: 'untested', last_error: null, updated_at: 0 };
function mount(ui: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return { ...render(<QueryClientProvider client={client}><PreferencesProvider>{ui}</PreferencesProvider></QueryClientProvider>), client };
}

describe('source workflows', () => {
  it('filters rendered cards by model and status and clears an empty result', async () => {
    vi.spyOn(api, 'sources').mockResolvedValue([source, { ...source, id: 'two', name: 'Beta API', enabled: false, models: ['model-b'] }]);
    mount(<SourcesPage />);
    await screen.findByRole('heading', { name: 'Alpha API' });
    fireEvent.change(screen.getByRole('textbox', { name: '搜索名称、地址或模型 ID' }), { target: { value: 'model-b' } });
    expect(screen.queryByRole('heading', { name: 'Alpha API' })).toBeNull();
    expect(screen.getByRole('heading', { name: 'Beta API' })).toBeTruthy();
    fireEvent.change(screen.getByRole('combobox', { name: '状态' }), { target: { value: 'enabled' } });
    expect(screen.getByRole('heading', { name: '没有匹配的上游' })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: '清除筛选' }));
    expect(screen.getByRole('heading', { name: 'Alpha API' })).toBeTruthy();
    expect(screen.getByRole('heading', { name: 'Beta API' })).toBeTruthy();
  });
  it('requires a source name and preserves form input across theme and language changes', () => {
    mount(<SourceForm onClose={vi.fn()} onSaved={vi.fn()} />);
    expect((screen.getByTestId('source-save') as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(screen.getByTestId('source-name'), { target: { value: 'My unsaved API' } });
    fireEvent.change(screen.getByTestId('modal-language-select'), { target: { value: 'en' } });
    fireEvent.click(screen.getByTestId('modal-theme-toggle'));
    expect((screen.getByTestId('source-name') as HTMLInputElement).value).toBe('My unsaved API');
    expect(screen.getByRole('dialog', { name: 'Add source' })).toBeTruthy();
    expect(document.documentElement.dataset.theme).toBe('light');
  });
  it('cancels through the cancel button and through Escape', () => {
    const close = vi.fn(); mount(<SourceForm onClose={close} onSaved={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: '取消' }));
    expect(close).toHaveBeenCalledTimes(1);
    // The panel used to be a native `<dialog>`, whose `cancel` event Escape fired
    // for free. It is a drawer now — the same shell as the picker that leads here —
    // so Escape is handled explicitly and that is what this asserts.
    fireEvent.keyDown(document, { key: 'Escape' });
    expect(close).toHaveBeenCalledTimes(2);
  });
});

describe('client setup', () => {
  it('generates examples only after explicit selection and warns about missing client keys', async () => {
    vi.spyOn(api,'sources').mockResolvedValue([source]); vi.spyOn(api,'keys').mockResolvedValue([]);
    mount(<ClientSetup />);
    const section=screen.getByRole('region',{name:'客户端接入'});
    await waitFor(()=>expect(within(section).getByRole('option',{name:'model-a@one — Alpha API'})).toBeTruthy());
    expect(within(section).queryByRole('textbox',{name:'curl 示例'})).toBeNull();
    fireEvent.change(within(section).getByRole('combobox'),{target:{value:JSON.stringify(['model-a','one'])}});
    const curl=within(section).getByRole('textbox',{name:'curl 示例'}) as HTMLTextAreaElement;
    expect(curl.value).toContain('model-a@one');expect(curl.value).toContain('GATEWAY_API_KEY');
    expect(within(section).getByText(/没有已启用的网关访问密钥/)).toBeTruthy();
  });
});
