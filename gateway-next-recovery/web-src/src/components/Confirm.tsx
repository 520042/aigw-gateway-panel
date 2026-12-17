import { useCallback, useState } from 'react';
import { usePreferences } from './Preferences';
import { Modal } from './Modal';

interface ConfirmState {
  message: string;
  resolve: (ok: boolean) => void;
}

/**
 * An in-app confirmation dialog, replacing the browser's blocking confirm().
 *
 * The native dialog could not be styled or translated consistently, and its
 * modal loop froze the page for any automation driving the console. Callers
 * await `ask(message)` and render `dialog` once in their tree; the returned
 * promise settles when the operator picks a button or presses Escape / close.
 */
export function useConfirm() {
  const { t } = usePreferences();
  const [state, setState] = useState<ConfirmState | null>(null);
  const ask = useCallback((message: string) => new Promise<boolean>(resolve => {
    setState({ message, resolve });
  }), []);
  const settle = (ok: boolean) => {
    if (!state) return;
    state.resolve(ok);
    setState(null);
  };
  const dialog = state
    ? <Modal title={t('confirmTitle')} onClose={() => settle(false)}>
      <div className="modal-body stack">
        <p>{state.message}</p>
        <div className="actions form-actions">
          <button type="button" className="button button-small" data-testid="confirm-cancel"
            onClick={() => settle(false)}>{t('cancel')}</button>
          <button type="button" className="button button-small button-primary" data-testid="confirm-ok"
            autoFocus onClick={() => settle(true)}>{t('confirmOk')}</button>
        </div>
      </div>
    </Modal>
    : null;
  return { ask, dialog };
}

interface PromptState {
  message: string;
  resolve: (value: string | null) => void;
}

/**
 * An in-app text prompt, replacing the browser's blocking prompt().
 *
 * Same reason as `useConfirm`: the native dialog is untranslatable and its
 * modal loop freezes any page driven by automation. Await `ask(message,
 * initial)`; resolves to the trimmed text or null when cancelled / emptied.
 */
export function usePrompt() {
  const { t } = usePreferences();
  const [state, setState] = useState<PromptState | null>(null);
  const [value, setValue] = useState('');
  const ask = useCallback((message: string, initial = '') => new Promise<string | null>(resolve => {
    setValue(initial);
    setState({ message, resolve });
  }), []);
  const settle = (ok: boolean) => {
    if (!state) return;
    const trimmed = value.trim();
    state.resolve(ok && trimmed ? trimmed : null);
    setState(null);
  };
  const dialog = state
    ? <Modal title={t('promptTitle')} onClose={() => settle(false)}>
      <form className="modal-body stack" onSubmit={event => { event.preventDefault(); settle(true); }}>
        <p>{state.message}</p>
        <input data-testid="prompt-input" value={value} autoFocus aria-label={state.message}
          onChange={event => setValue(event.target.value)} />
        <div className="actions form-actions">
          <button type="button" className="button button-small" data-testid="prompt-cancel"
            onClick={() => settle(false)}>{t('cancel')}</button>
          <button type="submit" className="button button-small button-primary" data-testid="prompt-ok"
            disabled={!value.trim()}>{t('confirmOk')}</button>
        </div>
      </form>
    </Modal>
    : null;
  return { ask, dialog };
}
