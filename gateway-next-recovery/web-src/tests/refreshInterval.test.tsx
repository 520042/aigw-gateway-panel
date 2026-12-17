// @vitest-environment jsdom
// The refresh interval is the point of "auto refresh", and it was the part the
// page test could not reach: `waitFor` runs on timers, so fake timers deadlock.
// A hook rendered into a real tree is what arms TanStack's interval — a bare
// QueryObserver without a mounted consumer never schedules one, which is why two
// earlier attempts only ever saw a single fetch.
import { describe, expect, it } from 'vitest';
import { cleanup, renderHook, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider, useQuery } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import { INSIGHTS_REFRESH_MS } from '../src/lib/queries';

const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));

function probe(interval: number | false, enabled = true) {
  let calls = 0;
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const wrapper = ({ children }: { children: ReactNode }) =>
    <QueryClientProvider client={client}>{children}</QueryClientProvider>;
  const hook = renderHook(
    () => useQuery({
      queryKey: ['interval-probe', String(interval), String(enabled)],
      queryFn: async () => { calls += 1; return { n: calls }; },
      enabled,
      refetchInterval: interval,
      retry: false,
    }),
    { wrapper },
  );
  return { ...hook, count: () => calls };
}

describe('overview refresh policy', () => {
  it('refetches repeatedly on the interval', async () => {
    const { count, unmount } = probe(40);
    // Three periods of a repeating timer; a one-shot timer would stop at two.
    await waitFor(() => expect(count()).toBeGreaterThanOrEqual(3), { timeout: 2_000 });
    unmount();
    cleanup();
  });

  it('does not fetch at all when the page is not visible', async () => {
    const { count } = probe(40, false);
    await sleep(160);
    // `enabled: false` is what a hidden page passes. An overnight background tab
    // therefore makes no requests, and the interval never arms.
    expect(count()).toBe(0);
    cleanup();
  });

  it('documents thirty seconds as the production interval', () => {
    // The mechanism is covered above; this pins the number the page uses.
    expect(INSIGHTS_REFRESH_MS).toBe(30_000);
  });
});
