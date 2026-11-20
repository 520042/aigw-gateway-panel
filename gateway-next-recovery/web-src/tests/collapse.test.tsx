// @vitest-environment jsdom
//
// The fold animation has a real tension to test: it needs the content in the DOM
// while the height transitions, but a folded list must not keep 200 cards mounted.
// Both halves are asserted here because either one alone looks correct.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, render, screen } from '@testing-library/react';
import { Collapse } from '../src/components/Collapse';

afterEach(() => { cleanup(); vi.useRealTimers(); });

describe('collapsing a region', () => {
  it('mounts content immediately when opened', () => {
    const view = render(<Collapse open={false} testId="fold"><p>body</p></Collapse>);
    expect(screen.queryByText('body')).toBeNull();
    view.rerender(<Collapse open testId="fold"><p>body</p></Collapse>);
    // Opening must not wait for a timer: the content has to be in the DOM for the
    // height transition to have anything to grow into.
    expect(screen.getByText('body')).toBeTruthy();
    expect(screen.getByTestId('fold').getAttribute('data-open')).toBe('true');
  });

  it('keeps content mounted during the closing transition, then drops it', async () => {
    vi.useFakeTimers();
    const view = render(<Collapse open testId="fold"><p>body</p></Collapse>);
    expect(screen.getByText('body')).toBeTruthy();
    view.rerender(<Collapse open={false} testId="fold"><p>body</p></Collapse>);
    // The row track is already collapsed, but the content is still there so the
    // 180ms height change has something to animate.
    expect(screen.getByTestId('fold').getAttribute('data-open')).toBe('false');
    expect(screen.getByText('body')).toBeTruthy();
    await act(async () => { vi.advanceTimersByTime(200); });
    // After the transition the content is gone: a folded list must not keep every
    // card constructed.
    expect(screen.queryByText('body')).toBeNull();
  });

  it('is marked hidden from assistive tech while closed', () => {
    const view = render(<Collapse open testId="fold"><p>body</p></Collapse>);
    expect(screen.getByTestId('fold').getAttribute('aria-hidden')).toBeNull();
    view.rerender(<Collapse open={false} testId="fold"><p>body</p></Collapse>);
    expect(screen.getByTestId('fold').getAttribute('aria-hidden')).toBe('true');
  });

  it('does not unmount early if it is reopened mid-transition', async () => {
    vi.useFakeTimers();
    const view = render(<Collapse open testId="fold"><p>body</p></Collapse>);
    view.rerender(<Collapse open={false} testId="fold"><p>body</p></Collapse>);
    await act(async () => { vi.advanceTimersByTime(50); });
    view.rerender(<Collapse open testId="fold"><p>body</p></Collapse>);
    await act(async () => { vi.advanceTimersByTime(300); });
    // A pending unmount timer from the first close must not fire after a reopen;
    // otherwise a fast double-click would leave an open, empty region.
    expect(screen.getByText('body')).toBeTruthy();
    expect(screen.getByTestId('fold').getAttribute('data-open')).toBe('true');
  });
});
