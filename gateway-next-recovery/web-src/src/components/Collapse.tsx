import { useEffect, useId, useRef, useState, type ReactNode } from 'react';

/**
 * A disclosure whose content animates open.
 *
 * Every fold in this console used to render `{open && <div>…</div>}`, which is
 * correct but abrupt: the content appears at full height and the page jumps by
 * several hundred pixels. That is what the operator described as "untidy".
 *
 * The animation uses `grid-template-rows: 0fr -> 1fr` on a wrapper, which is the
 * one CSS-only way to transition to a *content-derived* height: `height: auto` is
 * not animatable, and a fixed max-height either clips long lists or leaves a gap
 * under short ones.
 *
 * Keeping the children mounted while closed was the first attempt, and it is
 * wrong for a list: a folded block of 200 source cards would still construct every
 * one of them, and `inert` hides them from assistive tech but not from the DOM or
 * the layout engine. So opening mounts immediately, and closing unmounts once the
 * transition has finished.
 */
export interface CollapseProps {
  open: boolean;
  children: ReactNode;
  /** Extra classes for the inner content wrapper. */
  className?: string;
  /** Marks the region for assistive tech and for tests. */
  testId?: string;
  /** Matches the CSS transition duration; the unmount waits for it. */
  durationMs?: number;
}

export function Collapse({ open, children, className, testId, durationMs = 180 }: CollapseProps) {
  const id = useId();
  // `mounted` lags `open` on close so the transition has something to animate.
  const [mounted, setMounted] = useState(open);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    if (open) {
      if (timer.current) { clearTimeout(timer.current); timer.current = null; }
      setMounted(true);
      return;
    }
    // Nothing mounted means there is nothing to animate out.
    if (!mounted) return;
    timer.current = setTimeout(() => { setMounted(false); timer.current = null; }, durationMs);
    return () => {
      if (timer.current) { clearTimeout(timer.current); timer.current = null; }
    };
  }, [open, mounted, durationMs]);

  useEffect(() => () => { if (timer.current) clearTimeout(timer.current); }, []);

  return <div
    className="collapse"
    data-open={open ? 'true' : 'false'}
    data-testid={testId}
    id={id}
    aria-hidden={open ? undefined : 'true'}
  >
    <div className={className ? `collapse-inner ${className}` : 'collapse-inner'}>
      {mounted ? children : null}
    </div>
  </div>;
}
