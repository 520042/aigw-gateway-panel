// @vitest-environment jsdom
//
// Live progress: the Activity page's "Live" toggle opens an SSE stream read
// with fetch (the admin token has to ride in a header EventSource cannot set),
// and the panels above the table show what is running and what just finished.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { ActivityPage } from '../src/pages/Activity';
import { LiveRequests } from '../src/pages/activity/LiveRequests';
import { api } from '../src/lib/api';
import { setAdminToken } from '../src/lib/auth';

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider><ActivityPage /></PreferencesProvider></QueryClientProvider>);
}

/** A Response whose body emits the given text chunks one at a time. */
function sseResponse(chunks: string[]) {
  const encoder = new TextEncoder();
  const stream = new ReadableStream<Uint8Array>({
    start(controller) {
      // All chunks go out at once; the stream then stays open (a real SSE
      // connection does), so the reader waits for more rather than ending.
      for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
    },
  });
  // A plain object, not `new Response(...)`: jsdom's Response constructor locks
  // the stream and Node then refuses a second reader. This is what fetch sees.
  return { ok: true, status: 200, body: stream } as unknown as Response;
}

const snapshot = {
  live: [{ id: 'req_1', model: 'gpt-5', source_id: 'pc_a', elapsed_ms: 1500 }],
  live_count: 1,
  recent: [{
    id: 'req_0', model: 'claude', source_id: 'pc_b', status: 'success', status_code: 200,
    duration_ms: 420, stream: true, finished_at: 1_000,
  }],
  requests_total: 10,
  requests_failed: 1,
  requests_cancelled: 0,
};

beforeEach(() => {
  localStorage.setItem('gateway.console.lang', 'zh');
  setAdminToken('');
  vi.spyOn(api, 'requests').mockResolvedValue([]);
  vi.spyOn(api, 'providerConnections').mockResolvedValue([]);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); setAdminToken(''); });

describe('live progress stream', () => {
  it('sends the admin token in a header and renders the first snapshot', async () => {
    setAdminToken('admin-token-for-test');
    const frames = [
      `event: update\ndata: ${JSON.stringify(snapshot)}\n\n`,
      ': heartbeat\n\n',
    ];
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockResolvedValue(sseResponse(frames));
    mount();
    fireEvent.click(await screen.findByTestId('activity-live-toggle'));
    const panel = await screen.findByTestId('live-requests');
    await waitFor(() => expect(panel.textContent).toContain('gpt-5'));

    const streamCall = [...fetchSpy.mock.calls].reverse().find(([url]) => url === '/api/v1/requests/stream') as [string, RequestInit];
    expect(streamCall).toBeTruthy();
    const [, init] = streamCall;
    expect((init.headers as Headers).get('X-Gateway-Admin')).toBe('admin-token-for-test');
    expect((init.headers as Headers).get('Accept')).toBe('text/event-stream');
    expect(screen.getByTestId('live-count').textContent).toContain('1');
    expect(panel.textContent).toContain('claude');
  });

  it('picks up a later snapshot from the same stream', async () => {
    const second = {
      ...snapshot,
      live: [],
      live_count: 0,
      requests_total: 11,
      recent: [{ ...snapshot.recent[0], id: 'req_9', model: 'finished-model' }],
    };
    // One chunk arrives immediately; the second only when the test asks for it.
    const encoder = new TextEncoder();
    let controllerRef: ReadableStreamDefaultController<Uint8Array> | null = null;
    const delayed = {
      ok: true, status: 200,
      body: new ReadableStream<Uint8Array>({
        start(controller) {
          controllerRef = controller;
          controller.enqueue(encoder.encode(`event: update\ndata: ${JSON.stringify(snapshot)}\n\n`));
        },
      }),
    } as unknown as Response;
    vi.spyOn(globalThis, 'fetch').mockResolvedValue(delayed);
    mount();
    fireEvent.click(await screen.findByTestId('activity-live-toggle'));
    await waitFor(() => expect(screen.getByTestId('live-requests').textContent).toContain('gpt-5'));

    controllerRef!.enqueue(encoder.encode(`event: update\ndata: ${JSON.stringify(second)}\n\n`));
    await waitFor(() => expect(screen.getByTestId('live-requests').textContent).toContain('finished-model'));
    expect(screen.getByTestId('live-requests').textContent).not.toContain('gpt-5');
  });

  it('shows the elapsed time from the server figure plus local time since it arrived', () => {
    const at = 1_000_000;
    render(<PreferencesProvider><LiveRequests
      snapshot={{ ...snapshot, live: [{ id: 'req_1', model: 'gpt-5', elapsed_ms: 2_000 }] }}
      sources={[]} receivedAt={at} now={at + 5_000} /></PreferencesProvider>);
    // 2s measured by the gateway at publish + 5s since the frame arrived.
    expect(screen.getByTestId('live-elapsed-req_1').textContent).toBe('7,000 ms');
  });

  it('says it is reconnecting instead of looking live but silent', () => {
    render(<PreferencesProvider><LiveRequests snapshot={snapshot} sources={[]} state="reconnecting" /></PreferencesProvider>);
    expect(screen.getByTestId('live-reconnecting').textContent).toBe('连接断开，重连中…');
    cleanup();
    render(<PreferencesProvider><LiveRequests snapshot={snapshot} sources={[]} state="live" /></PreferencesProvider>);
    expect(screen.queryByTestId('live-reconnecting')).toBeNull();
  });

  it('refetches the request table when the stream reports a new completion', async () => {
    const first = { ...snapshot, recent: [] };
    const done = {
      ...snapshot,
      live: [], live_count: 0,
      recent: [{ ...snapshot.recent[0], id: 'req_new' }],
    };
    let push: ((text: string) => void) | null = null;
    const encoder = new TextEncoder();
    const delayed = {
      ok: true, status: 200,
      body: new ReadableStream<Uint8Array>({
        start(controller) {
          push = text => controller.enqueue(encoder.encode(text));
          controller.enqueue(encoder.encode(`event: update\ndata: ${JSON.stringify(first)}\n\n`));
        },
      }),
    } as unknown as Response;
    vi.spyOn(globalThis, 'fetch').mockResolvedValue(delayed);
    const requests = vi.spyOn(api, 'requests').mockResolvedValue([]);
    mount();
    fireEvent.click(await screen.findByTestId('activity-live-toggle'));
    await waitFor(() => expect(requests).toHaveBeenCalledTimes(1));
    push!(`event: update\ndata: ${JSON.stringify(done)}\n\n`);
    await waitFor(() => expect(requests.mock.calls.length).toBeGreaterThan(1));
  });

  it('shows the empty state and the running counter when nothing is happening', () => {
    render(<PreferencesProvider><LiveRequests
      snapshot={{ live: [], live_count: 0, recent: [], requests_total: 3, requests_failed: 0, requests_cancelled: 0 }}
      sources={[]} /></PreferencesProvider>);
    expect(screen.getByTestId('live-empty').textContent).toBe('暂无运行中或刚结束的请求');
    expect(screen.getByTestId('live-count').textContent).toContain('0');
    expect(screen.getByTestId('live-totals').textContent).toContain('3');
  });
});
