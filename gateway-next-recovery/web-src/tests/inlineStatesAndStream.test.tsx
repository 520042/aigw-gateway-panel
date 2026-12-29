// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { PreferencesProvider } from '../src/components/Preferences';
import { ErrorNotice } from '../src/components/UI';
import { ApiError } from '../src/lib/api';
import { PageVisibilityContext } from '../src/components/PageVisibility';
import { useRequestStream } from '../src/lib/progressStream';

beforeEach(() => {
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: { getItem: () => null, setItem: vi.fn(), removeItem: vi.fn() },
  });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

describe('inline error states', () => {
  it('shows a readable 403 reason without offering a retry that cannot change permissions', () => {
    const retry = vi.fn();
    render(<PreferencesProvider><ErrorNotice error={new ApiError(403, 'FORBIDDEN', '', 'forbidden')} retry={retry} /></PreferencesProvider>);
    expect(screen.getByRole('alert').textContent).toContain('没有权限');
    expect(screen.queryByRole('button', { name: '重试' })).toBeNull();
    expect(retry).not.toHaveBeenCalled();
  });
});

function setDocumentHidden(hidden: boolean) {
  Object.defineProperty(document, 'hidden', { configurable: true, get: () => hidden });
  document.dispatchEvent(new Event('visibilitychange'));
}

function StreamProbe() {
  const stream = useRequestStream(true);
  return <span data-testid="stream-state">{stream.state}</span>;
}

describe('active SSE lifecycle', () => {
  it('aborts an already-open fetch on hide, then opens exactly one replacement on return', async () => {
    setDocumentHidden(false);
    const calls: { signal: AbortSignal; reject: (error: unknown) => void }[] = [];
    vi.stubGlobal('fetch', vi.fn((_input: RequestInfo | URL, init?: RequestInit) => new Promise<Response>((resolve, reject) => {
      const signal = init?.signal as AbortSignal;
      calls.push({ signal, reject });
      signal.addEventListener('abort', () => reject(new DOMException('aborted', 'AbortError')), { once: true });
      // Keep the stream request pending, like a real SSE connection.
      void resolve;
    })));
    render(<PageVisibilityContext.Provider value={true}><StreamProbe /></PageVisibilityContext.Provider>);
    await vi.waitFor(() => expect(calls).toHaveLength(1));
    expect(calls[0].signal.aborted).toBe(false);
    setDocumentHidden(true);
    await vi.waitFor(() => expect(calls[0].signal.aborted).toBe(true));
    expect(calls).toHaveLength(1);
    setDocumentHidden(false);
    await vi.waitFor(() => expect(calls).toHaveLength(2));
    expect(calls[1].signal.aborted).toBe(false);
    // Visibility can fire more than once; only one active request is allowed.
    document.dispatchEvent(new Event('visibilitychange'));
    await new Promise(resolve => setTimeout(resolve, 20));
    expect(calls).toHaveLength(2);
  });
});
