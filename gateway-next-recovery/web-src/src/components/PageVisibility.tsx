import { createContext, useContext, useEffect, useState } from 'react';

// Visited pages stay mounted to preserve drafts. Native dialogs and background
// UI subscriptions must nevertheless follow whether their owning page is active.
export const PageVisibilityContext = createContext(true);

/**
 * True only while this page is the active route and the browser tab is visible.
 * Keeping the route mounted preserves drafts, while the document visibility
 * signal prevents polling/SSE from consuming resources in a background tab.
 */
export function usePageVisible(): boolean {
  const pageActive = useContext(PageVisibilityContext);
  const [documentVisible, setDocumentVisible] = useState(() =>
    typeof document === 'undefined' || !document.hidden,
  );
  useEffect(() => {
    const update = () => setDocumentVisible(!document.hidden);
    update();
    document.addEventListener('visibilitychange', update);
    return () => document.removeEventListener('visibilitychange', update);
  }, []);
  return pageActive && documentVisible;
}
