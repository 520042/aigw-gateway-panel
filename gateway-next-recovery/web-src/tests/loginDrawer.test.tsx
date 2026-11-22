// @vitest-environment jsdom
//
// The login drawer's lifecycle. What goes wrong in practice is not the happy
// path: it is polling that outlives the drawer, a transient check failure that
// kills a live flow, and a cancel that loses the flow id so nothing can be
// retried. Each of those is covered here.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { PreferencesProvider } from '../src/components/Preferences';
import { LoginDrawer } from '../src/pages/sources/LoginDrawer';
import { api, ApiError } from '../src/lib/api';
import type { Provider } from '../src/lib/types';

beforeEach(() => {
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: { getItem: () => null, setItem: () => {}, removeItem: () => {}, clear: () => {} },
  });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers(); });

const provider: Provider = {
  id: 'wb-gateway', name: { default: 'WorkBuddy' }, group: 'client', login: 'device',
  base_url: 'https://copilot.tencent.com', login_url: 'https://copilot.tencent.com/login',
  plugin_id: 'wb-gateway', login_params: { token_endpoint: 'https://copilot.tencent.com/token' }, models: [], note: null,
};

function mount(onAuthorized = vi.fn(), onClose = vi.fn()) {
  return render(<PreferencesProvider>
    <LoginDrawer provider={provider} name="acct" onClose={onClose} onAuthorized={onAuthorized} />
  </PreferencesProvider>);
}

describe('login drawer', () => {
  it('shows the device code and the authorize link while waiting', async () => {
    vi.spyOn(api, 'startPlatformLogin').mockResolvedValue({
      login_id: 'l1', platform: 'wb-gateway', authorize_url: 'https://copilot.tencent.com/login?s=1',
      instruction: 'Open the link', detail: { user_code: 'ABCD-1234' },
    });
    vi.spyOn(api, 'pollPlatformLogin').mockResolvedValue({ status: 'pending' });
    mount();
    await waitFor(() => expect(screen.getByTestId('login-user-code')).toBeTruthy());
    expect(screen.getByTestId('login-user-code').textContent).toContain('ABCD-1234');
    // The link must go to the platform, and a new tab must not leak the opener.
    const link = screen.getByTestId('login-authorize') as HTMLAnchorElement;
    expect(link.getAttribute('href')).toBe('https://copilot.tencent.com/login?s=1');
    expect(link.getAttribute('rel')).toContain('noopener');
  });

  it('stops polling once authorized and then never asks again', async () => {
    // The first poll already reports `authorized`, so the test never waits an
    // interval. What it proves is the stop: a further tick would call the platform
    // forever after the login succeeded.
    //
    // The drawer now stays open on success instead of closing itself, so the account
    // list is refreshed when the operator dismisses it — `onAuthorized` is therefore
    // asserted after clicking Done, not on the poll. The stop assertion is unchanged.
    vi.spyOn(api, 'startPlatformLogin').mockResolvedValue({ login_id: 'l1', platform: 'wb-gateway', authorize_url: 'https://a.example/x' });
    const poll = vi.spyOn(api, 'pollPlatformLogin').mockResolvedValue({ status: 'authorized' });
    const onAuthorized = vi.fn();
    mount(onAuthorized);
    // The success state is asserted on the step title (with its check icon), which is
    // the one place that says the flow finished. The status line is hidden then, so it
    // cannot be the signal.
    await waitFor(() => expect(screen.getByTestId('login-step').textContent).toContain('已授权'));
    const seen = poll.mock.calls.length;
    await new Promise(resolve => window.setTimeout(resolve, 80));
    expect(poll.mock.calls.length).toBe(seen);
    fireEvent.click(screen.getByTestId('login-cancel'));
    await waitFor(() => expect(onAuthorized).toHaveBeenCalled());
  });

  it('keeps waiting when a check fails transiently', async () => {
    // A transport blip is not the operator's fault and must not abandon a login
    // they may have already completed in the browser.
    vi.spyOn(api, 'startPlatformLogin').mockResolvedValue({ login_id: 'l1', platform: 'wb-gateway', authorize_url: 'https://a.example/x' });
    vi.spyOn(api, 'pollPlatformLogin')
      .mockRejectedValueOnce(new ApiError(502, 'LOGIN_POLL_FAILED', '', 'httpError'))
      .mockResolvedValue({ status: 'pending' });
    mount();
    await waitFor(() => expect(screen.getByText(/仍在等待/)).toBeTruthy());
    // The authorize link is still offered, so the flow is still usable.
    expect(screen.getByTestId('login-authorize')).toBeTruthy();
  });

  it('stops when the flow is gone rather than polling a dead id', async () => {
    vi.spyOn(api, 'startPlatformLogin').mockResolvedValue({ login_id: 'l1', platform: 'wb-gateway', authorize_url: 'https://a.example/x' });
    const poll = vi.spyOn(api, 'pollPlatformLogin')
      .mockRejectedValue(new ApiError(410, 'LOGIN_EXPIRED', '', 'httpError'));
    mount();
    await waitFor(() => expect(poll).toHaveBeenCalled());
    const seen = poll.mock.calls.length;
    await new Promise(resolve => window.setTimeout(resolve, 80));
    expect(poll.mock.calls.length).toBe(seen);
  });

  it('cancels the flow when the drawer closes', async () => {
    vi.spyOn(api, 'startPlatformLogin').mockResolvedValue({ login_id: 'l1', platform: 'wb-gateway', authorize_url: 'https://a.example/x' });
    vi.spyOn(api, 'pollPlatformLogin').mockResolvedValue({ status: 'pending' });
    const cancel = vi.spyOn(api, 'cancelPlatformLogin').mockResolvedValue(undefined);
    const onClose = vi.fn();
    mount(vi.fn(), onClose);
    await waitFor(() => expect(screen.getByTestId('login-cancel')).toBeTruthy());
    screen.getByTestId('login-cancel').click();
    await waitFor(() => expect(cancel).toHaveBeenCalledWith('l1'));
    expect(onClose).toHaveBeenCalled();
  });

  it('reports a failure to start without pretending to wait', async () => {
    vi.spyOn(api, 'startPlatformLogin').mockRejectedValue(new ApiError(400, 'LOGIN_FLOW_UNSUPPORTED', '', 'httpError'));
    mount();
    // The failure is reported with its own code, and no authorize link is offered
    // for a flow that never started.
    await waitFor(() => expect(screen.getByText('LOGIN_FLOW_UNSUPPORTED')).toBeTruthy());
    expect(screen.queryByTestId('login-authorize')).toBeNull();
  });

  it('renders a QR image for a qr flow instead of a link to open', async () => {
    // A QR flow has nothing to open: showing an authorize link would tell the
    // operator to do the wrong thing.
    vi.spyOn(api, 'startPlatformLogin').mockResolvedValue({
      login_id: 'l2', platform: 'apk-doubao', authorize_url: '',
      detail: { qr_png: 'iVBORw0KGgo=' },
    });
    vi.spyOn(api, 'pollPlatformLogin').mockResolvedValue({ status: 'pending' });
    mount();
    await waitFor(() => expect(screen.getByTestId('login-qr')).toBeTruthy());
    const image = screen.getByTestId('login-qr').querySelector('img') as HTMLImageElement;
    // Raw base64 is turned into a data URI; the image is never fetched from the
    // platform by the browser.
    expect(image.getAttribute('src')).toBe('data:image/png;base64,iVBORw0KGgo=');
    expect(screen.queryByTestId('login-authorize')).toBeNull();
  });
});
