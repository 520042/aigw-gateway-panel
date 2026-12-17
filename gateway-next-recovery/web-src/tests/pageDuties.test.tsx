// @vitest-environment jsdom
//
// Page duties, enforced as assertions.
//
// G6 removed the old sources and subscriptions pages. What must remain true is
// the split the operator asked for: installing a package is not approving a
// connection, and connection setup lives only on the Providers page.
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { PluginsPage } from '../src/pages/Plugins';
import { api } from '../src/lib/api';

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function () { this.setAttribute('open', ''); };
  HTMLDialogElement.prototype.close = function () { this.removeAttribute('open'); };
});
beforeEach(() => {
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: { getItem: () => null, setItem: () => {}, removeItem: () => {}, clear: () => {} },
  });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

function mount(ui: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider>{ui}</PreferencesProvider></QueryClientProvider>);
}

describe('page duties', () => {
  it('the plugins page separates installation from provider approval', async () => {
    vi.spyOn(api, 'marketPackages').mockResolvedValue({ packages: [], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } });
    const { container } = mount(<PluginsPage />);
    await screen.findByRole('heading', { name: '插件' });
    const text = container.textContent ?? '';
    expect(text).toContain('安装只是版本');
    expect(text).toContain('接入连接');
  });

  it('the plugins page points to access connections instead of owning connection setup', async () => {
    vi.spyOn(api, 'marketPackages').mockResolvedValue({ packages: [], runtime: { supported: false, reason: 'MAGPIE_RUNTIME_NOT_IMPLEMENTED' } });
    mount(<PluginsPage />);
    await screen.findByRole('heading', { name: '插件' });
    expect(screen.getByText(/能力批准与连接在「接入连接」中完成/)).toBeTruthy();
  });
});