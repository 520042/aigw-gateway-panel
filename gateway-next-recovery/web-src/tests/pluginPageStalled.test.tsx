// @vitest-environment jsdom
//
// A community page runs in a sandbox the console cannot inspect: if its script
// dies, or the service it ships never answers, the frame is simply blank. The
// reference isolates that into a "stopped working" card, and this covers that
// behaviour for pages (panels already had it).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { PluginPageInline } from '../src/pages/plugins/PluginPage';
import { api } from '../src/lib/api';

const session = {
  token: 't', expires_at: 1, base: '/pkg-page/pkg_page/t',
  frame_url: '/pkg-page/pkg_page/t/page/index.html',
  service_port: null, service_error: null,
  page: { file: 'page/index.html', permissions: ['usage:day'] },
};

// Advancing fake time also has to flush React's work: an effect scheduled by a
// state update (the one that arms the ready timer) runs in React's scheduler,
// not in the timer queue, so `act` is what makes it happen.
const tick = async (ms: number) => { await act(async () => { await vi.advanceTimersByTimeAsync(ms); }); };

// The open resolves on a microtask chain, so a single advance is not enough to
// be sure the frame exists: step until it does (the ready window is far longer
// than the settle, so this never eats into it).
async function settle() {
  for (let i = 0; i < 40 && !document.querySelector('iframe.plugin-page-iframe'); i++) await tick(100);
}

function mount() {
  return render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <PreferencesProvider>
        <PluginPageInline packageId="pkg_page" title="Usage board" />
      </PreferencesProvider>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  vi.spyOn(api, 'openPluginPage').mockResolvedValue(session);
});
afterEach(() => { cleanup(); vi.useRealTimers(); vi.restoreAllMocks(); });

describe('a page that does not answer', () => {
  it('turns the frame into a card after the ready window', async () => {
    vi.useFakeTimers();
    mount();
    // The frame mounts; nothing has said hello yet.
    await settle();
    expect(document.querySelector('iframe.plugin-page-iframe')).toBeTruthy();
    expect(screen.queryByTestId('plugin-page-stalled')).toBeNull();

    await tick(15_000);
    expect(screen.getByTestId('plugin-page-stalled').textContent).toContain('停止了工作');
    // The dead frame is gone, not hidden behind the card: its scripts stop too.
    expect(document.querySelector('iframe.plugin-page-iframe')).toBeNull();
  });

  it('keeps the frame when the page says hello in time', async () => {
    vi.useFakeTimers();
    mount();
    await settle();
    const frame = document.querySelector('iframe.plugin-page-iframe') as HTMLIFrameElement;
    // The bridge only accepts a message from its own frame.
    window.dispatchEvent(new MessageEvent('message', {
      data: { magpieBridge: true, id: 1, kind: 'ready' },
      source: frame.contentWindow as never,
    }));

    await tick(30_000);
    expect(screen.queryByTestId('plugin-page-stalled')).toBeNull();
    expect(document.querySelector('iframe.plugin-page-iframe')).toBeTruthy();
  });

  it('leaves a page alone that reads without ever awaiting ready', async () => {
    // The contract asks pages to await `ready`, but plenty of community pages
    // only call `read`. Silence is what the card is for, not a missing await.
    vi.useFakeTimers();
    vi.spyOn(api, 'readPluginPage').mockResolvedValue({ calls: 3 });
    vi.mocked(api.openPluginPage).mockResolvedValue({
      ...session, page: { file: 'i.html', permissions: ['usage:day'] },
    });
    mount();
    await settle();
    const frame = document.querySelector('iframe.plugin-page-iframe') as HTMLIFrameElement;
    window.dispatchEvent(new MessageEvent('message', {
      data: { magpieBridge: true, id: 7, kind: 'read', payload: { name: 'usage:day', params: { date: '2026-12-21' } } },
      source: frame.contentWindow as never,
    }));

    await tick(30_000);
    expect(screen.queryByTestId('plugin-page-stalled')).toBeNull();
    expect(document.querySelector('iframe.plugin-page-iframe')).toBeTruthy();
    expect(api.readPluginPage).toHaveBeenCalled();
  });

  it('reopens the page from the card', async () => {
    vi.useFakeTimers();
    mount();
    await settle();
    await tick(15_500);
    const open = vi.mocked(api.openPluginPage);
    expect(open).toHaveBeenCalledTimes(1);

    await act(async () => { fireEvent.click(screen.getByTestId('plugin-page-retry')); });
    await settle();
    expect(open).toHaveBeenCalledTimes(2);
    expect(document.querySelector('iframe.plugin-page-iframe')).toBeTruthy();
  });

  it('names the service failure on the card when the page brought one', async () => {
    vi.useFakeTimers();
    vi.mocked(api.openPluginPage).mockResolvedValue({
      ...session, service_error: 'the page service said nothing',
    });
    mount();
    await settle();
    await tick(15_500);
    expect(screen.getByTestId('plugin-page-stalled').textContent)
      .toContain('the page service said nothing');
    // The reason appears once: the note under the frame is not also shown.
    expect(screen.queryByTestId('plugin-page-service')).toBeNull();
  });
});
