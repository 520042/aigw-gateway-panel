// @vitest-environment jsdom
//
// The Activity page's CSV export: one click, one download, no React state
// holding the file. jsdom has no createObjectURL, so the test stubs it and
// records the blob the page hands to the anchor.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { ActivityPage } from '../src/pages/Activity';
import { api } from '../src/lib/api';
import type { RequestRecord } from '../src/lib/types';

const rows: RequestRecord[] = [
  {
    id: 'req_1', source_id: 'pc_a', model: 'm', key_id: null, status: 'success',
    status_code: 200, error_code: null, stream: false, ttfb_ms: 5, duration_ms: 10,
    usage: { input_tokens: 1, output_tokens: 2, total_tokens: 3 },
    agent: null, purpose: null, cost_usd: null, created_at: 1_700_000_000_000,
  },
];

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider><ActivityPage /></PreferencesProvider></QueryClientProvider>);
}

let createObjectURL: ReturnType<typeof vi.fn>;
let revokeObjectURL: ReturnType<typeof vi.fn>;
let clicked: HTMLAnchorElement | null;

beforeEach(() => {
  localStorage.setItem('gateway.console.lang', 'zh');
  vi.spyOn(api, 'requests').mockResolvedValue(rows);
  vi.spyOn(api, 'providerConnections').mockResolvedValue([]);
  createObjectURL = vi.fn(() => 'blob:requests');
  revokeObjectURL = vi.fn();
  Object.defineProperty(URL, 'createObjectURL', { configurable: true, value: createObjectURL });
  Object.defineProperty(URL, 'revokeObjectURL', { configurable: true, value: revokeObjectURL });
  clicked = null;
  // The anchor must be attached for the click to be a real download; capturing
  // it from the DOM at click time proves it was in the document.
  vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (this: HTMLAnchorElement) {
    clicked = this;
  });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('activity csv export', () => {
  it('downloads the blob the export endpoint returned', async () => {
    const csv = new Blob(['id,created_at\nreq_1,1700000000000\n'], { type: 'text/csv' });
    const exportCsv = vi.spyOn(api, 'requestsCsv').mockResolvedValue(csv);
    mount();
    const button = await screen.findByTestId('activity-export-csv');
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));

    fireEvent.click(button);
    await waitFor(() => expect(exportCsv).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(clicked).not.toBeNull());

    expect(createObjectURL).toHaveBeenCalledWith(csv);
    expect(clicked?.download).toBe('requests.csv');
    expect(clicked?.getAttribute('href')).toBe('blob:requests');
    expect(revokeObjectURL).toHaveBeenCalledWith('blob:requests');
    // The anchor is detached after the click; leaving it in the DOM would keep
    // a hidden node per export.
    expect(document.querySelector('a[download="requests.csv"]')).toBeNull();
  });

  it('stays disabled while the log is empty', async () => {
    vi.spyOn(api, 'requests').mockResolvedValue([]);
    mount();
    const button = await screen.findByTestId('activity-export-csv');
    expect((button as HTMLButtonElement).disabled).toBe(true);
  });
});
