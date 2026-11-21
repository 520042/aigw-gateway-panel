import { useEffect, useRef, type ReactNode } from 'react';
import { X } from 'lucide-react';
import { usePreferences } from './Preferences';
import { PreferenceControls } from './PreferenceControls';

/**
 * The one side panel in the console.
 *
 * Adding a source used to open a centred `<dialog>` while choosing a platform
 * opened a right-hand drawer — two different shells for two steps of the same
 * task. The operator noticed, and they were right: the form looked like a
 * different kind of thing from the picker that led to it.
 *
 * A `<dialog>` element was convenient (native Escape, native focus trapping) but
 * it cannot be a side panel: `showModal()` centres it and a side panel needs to
 * slide in and keep the page visible behind. So the behaviours the element gave
 * for free are implemented here, deliberately and visibly:
 *
 *   * Escape closes, unless a request is in flight;
 *   * focus moves into the panel and is restored on close;
 *   * Tab stays inside while it is open;
 *   * the page behind does not scroll.
 */
export interface DrawerProps {
  title: string;
  children: ReactNode;
  onClose: () => void;
  /** Blocks Escape and the close button while work is in flight. */
  busy?: boolean;
  /** Wider variant for panels with two columns. */
  wide?: boolean;
  testId?: string;
}

const FOCUSABLE = 'a[href],button:not([disabled]),input:not([disabled]),select:not([disabled]),textarea:not([disabled]),[tabindex]:not([tabindex="-1"])';

export function Drawer({ title, children, onClose, busy = false, wide = false, testId }: DrawerProps) {
  const panel = useRef<HTMLElement>(null);
  const { t } = usePreferences();

  // Escape, focus trap, and scroll lock. Split into one effect so the listeners
  // are added and removed together; a half-removed trap is worse than none.
  useEffect(() => {
    const node = panel.current;
    if (!node) return;
    const previous = document.activeElement as HTMLElement | null;
    const bodyOverflow = document.body.style.overflow;
    document.body.style.overflow = 'hidden';

    function onKeyDown(event: KeyboardEvent) {
      if (event.key === 'Escape') {
        if (busy) return;
        event.preventDefault();
        onClose();
        return;
      }
      if (event.key !== 'Tab' || !node) return;
      const items = [...node.querySelectorAll<HTMLElement>(FOCUSABLE)]
        .filter(element => element.offsetParent !== null || element === document.activeElement);
      if (!items.length) return;
      const first = items[0];
      const last = items[items.length - 1];
      // Wrap at the ends rather than letting focus escape to the page behind.
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    }

    document.addEventListener('keydown', onKeyDown);
    // Move focus into the panel: the first field, or the panel itself. Done after
    // a frame so the element is laid out and focusable.
    const raf = requestAnimationFrame(() => {
      const target = node.querySelector<HTMLElement>('[autofocus]')
        ?? node.querySelector<HTMLElement>(FOCUSABLE)
        ?? node;
      target.focus({ preventScroll: true });
    });

    return () => {
      cancelAnimationFrame(raf);
      document.removeEventListener('keydown', onKeyDown);
      document.body.style.overflow = bodyOverflow;
      previous?.focus?.({ preventScroll: true });
    };
  }, [busy, onClose]);

  return <div className="drawer-backdrop" role="presentation"
    onClick={event => { if (event.target === event.currentTarget && !busy) onClose(); }}>
    <aside
      ref={panel}
      className={`drawer${wide ? ' drawer-wide' : ''}`}
      role="dialog"
      aria-modal="true"
      aria-label={title}
      tabIndex={-1}
      data-testid={testId}
    >
      <div className="drawer-head">
        <h2>{title}</h2>
        <div className="drawer-tools">
          <PreferenceControls modal />
          {/* A stable test id: the visible label is translated, so anything that
              needs to find this button (the UI audit closes each drawer before
              opening the next) cannot key on the text. */}
          <button type="button" className="icon-button" data-testid="drawer-close" aria-label={t('close')} onClick={onClose} disabled={busy}>
            <X size={18} />
          </button>
        </div>
      </div>
      {children}
    </aside>
  </div>;
}
