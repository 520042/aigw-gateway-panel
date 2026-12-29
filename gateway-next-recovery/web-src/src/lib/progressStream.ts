import { useCallback, useEffect, useRef, useState } from 'react';
import { usePageVisible } from '../components/PageVisibility';
import { adminToken } from './auth';

/** One running request, as the gateway reports it. */
export interface LiveRequest {
  id: string;
  model: string;
  source_id?: string;
  elapsed_ms: number;
}

/** One request that just settled. */
export interface RecentRequest {
  id: string;
  model: string;
  source_id?: string;
  status: string;
  status_code: number;
  error_code?: string;
  duration_ms: number;
  stream: boolean;
  finished_at: number;
}

export interface ProgressSnapshot {
  live: LiveRequest[];
  live_count: number;
  recent: RecentRequest[];
  requests_total: number;
  requests_failed: number;
  requests_cancelled: number;
}

export type StreamState = 'off' | 'connecting' | 'live' | 'reconnecting';

const STREAM_PATH = '/api/v1/requests/stream';

/**
 * Read the SSE stream with `fetch` rather than `EventSource`: the admin token
 * has to travel in `X-Gateway-Admin`, which `EventSource` cannot send. The
 * parser is the minimal SSE shape (event/data lines, blank-line dispatch) —
 * enough for the gateway's own three event kinds and no dependency.
 */
async function readStream(
  signal: AbortSignal,
  onSnapshot: (snapshot: ProgressSnapshot) => void,
  onOpen: () => void,
  onDown: () => void,
): Promise<void> {
  const token = adminToken();
  const headers = new Headers({ Accept: 'text/event-stream' });
  if (token) headers.set('X-Gateway-Admin', token);
  let response: Response;
  try {
    response = await fetch(STREAM_PATH, { headers, credentials: 'same-origin', cache: 'no-store', signal });
  } catch (error) {
    if (signal.aborted) return;
    throw error;
  }
  if (!response.ok || !response.body) {
    throw new Error(`stream ${response.status}`);
  }
  onOpen();
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let buffer = '';
  let eventName = '';
  let dataLines: string[] = [];
  for (;;) {
    const { value, done } = await reader.read();
    if (done) {
      // The stream ended (gateway restart, proxy timeout): ask the caller to
      // reconnect. The next first frame is a full snapshot.
      onDown();
      break;
    }
    buffer += decoder.decode(value, { stream: true });
    for (;;) {
      const newline = buffer.indexOf('\n');
      if (newline < 0) break;
      const line = buffer.slice(0, newline).replace(/\r$/, '');
      buffer = buffer.slice(newline + 1);
      if (line === '') {
        if (dataLines.length) {
          const raw = dataLines.join('\n');
          if (eventName === 'update') {
            try {
              onSnapshot(JSON.parse(raw) as ProgressSnapshot);
            } catch { /* malformed frame: ignore, the next snapshot supersedes it */ }
          }
          dataLines = [];
          eventName = '';
        }
        continue;
      }
      if (line.startsWith(':')) continue; // heartbeat comment
      if (line.startsWith('event:')) eventName = line.slice(6).trim();
      else if (line.startsWith('data:')) dataLines.push(line.slice(5).trimStart());
    }
  }
  onDown();
}

/**
 * Subscribe to live request progress. `enabled` switches the stream on and off
 * from the page (the Activity page has a "Live" toggle so an idle console is
 * not holding an open request). Reconnects with a short backoff when the stream
 * drops; the first frame of every reconnect is a full snapshot, so no missed
 * event can leave stale state behind.
 */
export function useRequestStream(enabled: boolean): {
  state: StreamState;
  snapshot: ProgressSnapshot | null;
  /** Local clock when `snapshot` arrived: elapsed times tick from here. */
  receivedAt: number;
  stops: number;
} {
  const pageVisible = usePageVisible();
  const active = enabled && pageVisible;
  const [state, setState] = useState<StreamState>('off');
  const [snapshot, setSnapshot] = useState<ProgressSnapshot | null>(null);
  const [receivedAt, setReceivedAt] = useState(0);
  const [stops, setStops] = useState(0);
  const stopsRef = useRef(0);

  const noteDown = useCallback(() => {
    stopsRef.current += 1;
    setStops(stopsRef.current);
  }, []);

  useEffect(() => {
    if (!enabled) {
      setState('off');
      setSnapshot(null);
      setReceivedAt(0);
      return;
    }
    // Keep the last snapshot for a smooth return, but never hold an SSE request
    // while this route or the browser tab is hidden.
    if (!active) {
      setState('off');
      return;
    }
    const controller = new AbortController();
    let stopped = false;
    let backoff = 1000;
    setState('connecting');
    const run = async () => {
      while (!stopped && !controller.signal.aborted) {
        try {
          await readStream(
            controller.signal,
            next => {
              backoff = 1000;
              setSnapshot(next);
              setReceivedAt(Date.now());
              setState('live');
            },
            () => setState(current => (current === 'reconnecting' ? current : 'connecting')),
            () => { if (!stopped) noteDown(); },
          );
        } catch (error) {
          /* network error or non-2xx: fall through to the backoff below */
        }
        if (stopped || controller.signal.aborted) break;
        setState('reconnecting');
        await new Promise(resolve => setTimeout(resolve, backoff));
        backoff = Math.min(backoff * 2, 10_000);
      }
    };
    void run();
    return () => {
      stopped = true;
      controller.abort();
      setState('off');
    };
  }, [enabled, active, noteDown]);

  return { state, snapshot, receivedAt, stops };
}
