// @vitest-environment jsdom
//
// A panel that is only *present* is not a working panel. The login flow was an
// inline `panel` at the bottom of the sources page, so on a phone tapping "log in"
// appeared to do nothing: the code to type was 3000px below the fold. Every test
// passed, because they all asked "is it in the DOM".
//
// These ask the question the operator asks: is it on screen, is it modal, and can
// I close it the way I close the other panels.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { LoginDrawer } from '../src/pages/providers/LoginDrawer';
import { api } from '../src/lib/api';
import type { Provider } from '../src/lib/types';

const provider: Provider = {
  id: 'cline', name: { default: 'Cline' }, group: 'client', login: 'device',
  base_url: 'https://api.cline.bot', login_url: null, plugin_id: 'cline',
  login_params: null, note: null,
};

function mount(onClose = vi.fn()) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  const view = render(
    <QueryClientProvider client={client}>
      <PreferencesProvider><LoginDrawer provider={provider} name="Cline" onClose={onClose} onAuthorized={() => {}} /></PreferencesProvider>
    </QueryClientProvider>,
  );
  // Both are needed by different tests: the close spy, and the unmount handle for
  // the scroll-lock release.
  return { onClose, view };
}

beforeEach(() => {
  Object.defineProperty(window, 'localStorage', { configurable: true, value: { getItem: () => null, setItem: () => {}, removeItem: () => {}, clear: () => {} } });
  vi.spyOn(api, 'startPlatformLogin').mockResolvedValue({
    id: 'login_1', status: 'pending',
    detail: { user_code: 'ABCD-1234', verification_uri: 'https://example/device' },
  } as never);
  vi.spyOn(api, 'pollPlatformLogin').mockResolvedValue({ status: 'pending' } as never);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('the login panel', () => {
  it('renders as a modal drawer, not inline in the page', async () => {
    mount();
    const panel = await screen.findByTestId('login-drawer');
    // `aria-modal` is what makes it a panel over the page; the inline version had
    // `role="dialog"` without it, which is a dialog in name only.
    expect(panel.getAttribute('aria-modal')).toBe('true');
    // A backdrop position-fixes it, so it is on screen whatever the scroll is.
    const backdrop = panel.parentElement;
    expect(backdrop?.className).toContain('drawer-backdrop');
  });

  it('locks the page behind it while open, and releases on unmount', async () => {
    const { view } = mount();
    await screen.findByTestId('login-drawer');
    expect(document.body.style.overflow).toBe('hidden');
    view.unmount();
    expect(document.body.style.overflow).not.toBe('hidden');
  });

  it('closes on Escape, the same as every other panel', async () => {
    const { onClose } = mount();
    await screen.findByTestId('login-drawer');
    fireEvent.keyDown(document, { key: 'Escape' });
    await waitFor(() => expect(onClose).toHaveBeenCalled());
  });

  it('shows the code the operator has to act on', async () => {
    mount();
    // The whole reason the panel failing silently mattered: this is the one piece
    // of information the flow cannot proceed without.
    expect(await screen.findByTestId('login-user-code')).toBeTruthy();
    expect(screen.getByText('ABCD-1234')).toBeTruthy();
  });
});
