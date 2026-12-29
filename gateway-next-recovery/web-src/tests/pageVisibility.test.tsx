// @vitest-environment jsdom
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { PreferencesProvider } from '../src/components/Preferences';
import { PageVisibilityContext, usePageVisible } from '../src/components/PageVisibility';
import { useRequestStream } from '../src/lib/progressStream';
import { Modal } from '../src/components/Modal';

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function () { this.setAttribute('open', ''); };
  HTMLDialogElement.prototype.close = function () { this.removeAttribute('open'); };
});
beforeEach(() => { Object.defineProperty(window, 'localStorage', { configurable: true, value: { getItem: () => null, setItem: vi.fn() } }); });
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

it('releases the native dialog while its page is inactive and preserves its draft', () => {
  const close = vi.fn();
  const view = (active: boolean) => <PreferencesProvider><PageVisibilityContext.Provider value={active}><div hidden={!active}><Modal title="Draft" onClose={close}><input aria-label="Draft name" defaultValue="" /></Modal></div></PageVisibilityContext.Provider></PreferencesProvider>;
  const { rerender } = render(view(true));
  const input = screen.getByRole('textbox', { name: 'Draft name' }) as HTMLInputElement;
  fireEvent.change(input, { target: { value: 'keep this draft' } });
  const dialog = screen.getByRole('dialog', { name: 'Draft' }) as HTMLDialogElement;
  expect(dialog.open).toBe(true);
  rerender(view(false));
  expect(dialog.open).toBe(false);
  expect(close).not.toHaveBeenCalled();
  rerender(view(true));
  expect(dialog.open).toBe(true);
  expect((screen.getByRole('textbox', { name: 'Draft name' }) as HTMLInputElement).value).toBe('keep this draft');
});

/** Flip `document.hidden` and fire the event a real tab switch fires. */
function setDocumentHidden(hidden: boolean) {
  Object.defineProperty(document, 'hidden', { configurable: true, get: () => hidden });
  document.dispatchEvent(new Event('visibilitychange'));
}

function VisibilityProbe() {
  return <span data-testid="probe">{usePageVisible() ? 'visible' : 'hidden'}</span>;
}

function StreamProbe() {
  const stream = useRequestStream(true);
  return <span data-testid="stream">{stream.state}</span>;
}

it('treats a hidden browser tab as inactive, not just an inactive route', async () => {
  setDocumentHidden(false);
  render(<PageVisibilityContext.Provider value={true}><VisibilityProbe /></PageVisibilityContext.Provider>);
  expect(screen.getByTestId('probe').textContent).toBe('visible');
  setDocumentHidden(true);
  await waitFor(() => expect(screen.getByTestId('probe').textContent).toBe('hidden'));
  setDocumentHidden(false);
  await waitFor(() => expect(screen.getByTestId('probe').textContent).toBe('visible'));
});

it('stops opening the SSE stream while the tab is hidden and resumes on return', async () => {
  const fetchSpy = vi.fn(() => Promise.reject(new Error('offline')));
  vi.stubGlobal('fetch', fetchSpy);
  setDocumentHidden(false);
  render(<PageVisibilityContext.Provider value={true}><StreamProbe /></PageVisibilityContext.Provider>);
  await waitFor(() => expect(fetchSpy).toHaveBeenCalled());
  setDocumentHidden(true);
  await waitFor(() => expect(screen.getByTestId('stream').textContent).toBe('off'));
  const parked = fetchSpy.mock.calls.length;
  // The reconnect loop must not keep dialling in the background.
  await new Promise(resolve => setTimeout(resolve, 60));
  expect(fetchSpy.mock.calls.length).toBe(parked);
  setDocumentHidden(false);
  await waitFor(() => expect(fetchSpy.mock.calls.length).toBeGreaterThan(parked));
});
