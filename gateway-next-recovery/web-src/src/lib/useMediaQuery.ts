import { useEffect, useState } from 'react';

/**
 * Track a CSS media query from React.
 *
 * The paging caps on the sources, plugins and activity pages depend on the
 * layout width: a card per row fits eight on a phone and thirty on a desktop.
 * Reading `matchMedia().matches` during render is not enough — resizing the
 * window, or rotating a phone, changes the answer without React re-rendering, so
 * the page keeps the other layout's cap until something else forces an update.
 *
 * `initial` is used for the server-rendered and pre-effect render. It defaults to
 * false because every query in this app is a narrowing one (`max-width`), and
 * assuming "not narrow" during the first paint matches what a desktop shows.
 */
export function useMediaQuery(query: string, initial = false): boolean {
  const [matches, setMatches] = useState(() => {
    try {
      return window.matchMedia(query).matches;
    } catch {
      return initial;
    }
  });
  useEffect(() => {
    let list: MediaQueryList;
    try {
      list = window.matchMedia(query);
    } catch {
      return;
    }
    const update = () => setMatches(list.matches);
    // Read once on mount: the query may have changed between the state
    // initialiser and the effect (a fast resize during hydration).
    update();
    list.addEventListener('change', update);
    return () => list.removeEventListener('change', update);
  }, [query]);
  return matches;
}

/** The breakpoint the layout uses for single-column phone mode. */
export const NARROW_QUERY = '(max-width: 760px)';

export function useNarrowLayout(): boolean {
  return useMediaQuery(NARROW_QUERY);
}
