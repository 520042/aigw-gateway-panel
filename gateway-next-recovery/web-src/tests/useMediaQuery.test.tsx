// @vitest-environment jsdom
//
// The paging caps read the layout width. Reading `matchMedia` during render looks
// correct and passes a screenshot, but a resize then changes the answer without
// React re-rendering — which is exactly the bug this hook exists to prevent, so
// the resize path is what these tests exercise.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, render, screen } from '@testing-library/react';
import { useMediaQuery, useNarrowLayout } from '../src/lib/useMediaQuery';

/** A controllable MediaQueryList stand-in. */
function fakeMatchMedia(initial: Record<string, boolean>) {
  const listeners = new Map<string, Set<() => void>>();
  const state = { ...initial };
  const media = (query: string) => ({
    get matches() { return state[query] ?? false; },
    media: query,
    addEventListener: (_: string, listener: () => void) => {
      if (!listeners.has(query)) listeners.set(query, new Set());
      listeners.get(query)!.add(listener);
    },
    removeEventListener: (_: string, listener: () => void) => { listeners.get(query)?.delete(listener); },
  });
  return {
    media,
    set(query: string, value: boolean) {
      state[query] = value;
      listeners.get(query)?.forEach(listener => listener());
    },
    listenerCount: (query: string) => listeners.get(query)?.size ?? 0,
  };
}

beforeEach(() => {});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

function Probe({ query }: { query: string }) {
  const matches = useMediaQuery(query);
  return <span data-testid="value">{matches ? 'match' : 'no'}</span>;
}

describe('useMediaQuery', () => {
  it('reports the initial value from matchMedia', () => {
    const fake = fakeMatchMedia({ '(max-width: 760px)': true });
    vi.stubGlobal('matchMedia', fake.media);
    render(<Probe query="(max-width: 760px)" />);
    expect(screen.getByTestId('value').textContent).toBe('match');
  });

  it('follows a later change instead of freezing the first answer', () => {
    const fake = fakeMatchMedia({ '(max-width: 760px)': false });
    vi.stubGlobal('matchMedia', fake.media);
    render(<Probe query="(max-width: 760px)" />);
    expect(screen.getByTestId('value').textContent).toBe('no');
    // This is the resize / rotation path.
    act(() => fake.set('(max-width: 760px)', true));
    expect(screen.getByTestId('value').textContent).toBe('match');
  });

  it('removes its listener on unmount, so a resize cannot update a dead tree', () => {
    const fake = fakeMatchMedia({ '(max-width: 760px)': false });
    vi.stubGlobal('matchMedia', fake.media);
    const view = render(<Probe query="(max-width: 760px)" />);
    expect(fake.listenerCount('(max-width: 760px)')).toBe(1);
    view.unmount();
    expect(fake.listenerCount('(max-width: 760px)')).toBe(0);
  });

  it('survives an environment without matchMedia', () => {
    vi.stubGlobal('matchMedia', () => { throw new Error('unsupported'); });
    // A browser that refuses the query must not blank the page; it falls back to
    // the desktop assumption the caller passed.
    render(<Probe query="(max-width: 760px)" />);
    expect(screen.getByTestId('value').textContent).toBe('no');
  });

  it('exposes the layout breakpoint the pages share', () => {
    const fake = fakeMatchMedia({ '(max-width: 760px)': true });
    vi.stubGlobal('matchMedia', fake.media);
    function LayoutProbe() { return <span data-testid="narrow">{useNarrowLayout() ? 'narrow' : 'wide'}</span>; }
    render(<LayoutProbe />);
    expect(screen.getByTestId('narrow').textContent).toBe('narrow');
  });
});
