import { createContext, useContext } from 'react';

// Visited pages stay mounted to preserve drafts. Native dialogs and background
// UI subscriptions must nevertheless follow whether their owning page is active.
export const PageVisibilityContext = createContext(true);
export function usePageVisible(): boolean {
  return useContext(PageVisibilityContext);
}
