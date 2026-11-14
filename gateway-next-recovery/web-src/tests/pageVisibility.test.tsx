// @vitest-environment jsdom
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { PreferencesProvider } from '../src/components/Preferences';
import { PageVisibilityContext } from '../src/components/PageVisibility';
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
