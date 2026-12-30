// @vitest-environment jsdom
//
// The OTLP panel on the Activity page shows only when the gateway has export on;
// the probe button reports the collector's verdict.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { ActivityPage } from '../src/pages/Activity';
import { OtlpPanel } from '../src/pages/activity/OtlpPanel';
import { api } from '../src/lib/api';
import type { OtlpStatus } from '../src/lib/types';

const disabled: OtlpStatus = {
  enabled: false, endpoint: null, header_names: [], sample_rate: 1,
  queued: 0, dropped: 0, delivered: 0, failed: 0, last_error: null,
};
const enabled: OtlpStatus = {
  enabled: true, endpoint: 'http://collector:4318/v1/traces', header_names: ['authorization'],
  sample_rate: 1, queued: 5, dropped: 1, delivered: 4, failed: 0, last_error: null,
};

function wrap(node: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider>{node}</PreferencesProvider></QueryClientProvider>);
}

beforeEach(() => {
  localStorage.setItem('gateway.console.lang', 'zh');
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('otlp panel', () => {
  it('stays out of the way when export is not configured', async () => {
    vi.spyOn(api, 'otlp').mockResolvedValue(disabled);
    wrap(<OtlpPanel />);
    await waitFor(() => expect(api.otlp).toHaveBeenCalled());
    expect(screen.queryByTestId('otlp-panel')).toBeNull();
  });

  it('lists endpoint, header names and counters when configured', async () => {
    vi.spyOn(api, 'otlp').mockResolvedValue(enabled);
    wrap(<OtlpPanel />);
    const panel = await screen.findByTestId('otlp-panel');
    expect(panel.textContent).toContain('http://collector:4318/v1/traces');
    expect(panel.textContent).toContain('authorization');
    expect(panel.textContent).toContain('入队 5');
    expect(panel.textContent).toContain('已送达 4');
    expect(panel.textContent).toContain('丢弃 1');
    expect(panel.textContent).toContain('失败 0');
  });

  it('sends a probe span and shows the collector verdict', async () => {
    vi.spyOn(api, 'otlp').mockResolvedValue(enabled);
    const probe = vi.spyOn(api, 'otlpTest').mockResolvedValue({
      ok: true, delivered: true, message: 'collector answered 200',
    });
    wrap(<OtlpPanel />);
    fireEvent.click(await screen.findByTestId('otlp-probe'));
    await waitFor(() => expect(probe).toHaveBeenCalledTimes(1));
    const result = await screen.findByTestId('otlp-probe-result');
    expect(result.textContent).toContain('采集器应答成功');
    expect(result.textContent).toContain('collector answered 200');
  });

  it('states a failed status read instead of pretending export is off', async () => {
    const spy = vi.spyOn(api, 'otlp')
      .mockRejectedValueOnce(new Error('otlp status unavailable'))
      .mockResolvedValue(enabled);
    wrap(<OtlpPanel />);
    const block = await screen.findByTestId('otlp-error');
    expect(within(block).getByRole('alert').textContent).toContain('操作未完成');
    // "Cannot ask" must not look like "not configured": no panel, but a stated reason.
    expect(screen.queryByTestId('otlp-panel')).toBeNull();
    fireEvent.click(within(block).getByRole('button', { name: '重试' }));
    await waitFor(() => expect(spy).toHaveBeenCalledTimes(2));
    expect(await screen.findByTestId('otlp-panel')).toBeTruthy();
    expect(screen.queryByTestId('otlp-error')).toBeNull();
  });

  it('keeps the enabled panel and says so when a later poll fails', async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
    vi.spyOn(api, 'otlp').mockResolvedValueOnce(enabled).mockRejectedValue(new Error('collector unreachable'));
    render(<QueryClientProvider client={client}><PreferencesProvider><OtlpPanel /></PreferencesProvider></QueryClientProvider>);
    const panel = await screen.findByTestId('otlp-panel');
    await client.refetchQueries({ queryKey: ['otlp'] });
    // The numbers on screen are the last reading, so the panel stays; the failure
    // is stated above them rather than replacing them with nothing.
    const alert = await within(panel).findByRole('alert');
    expect(alert.textContent).toContain('操作未完成');
    expect(within(panel).getByTestId('otlp-stats').textContent).toContain('入队 5');
  });

  it('is rendered on the activity page alongside the table', async () => {
    vi.spyOn(api, 'requests').mockResolvedValue([]);
    vi.spyOn(api, 'providerConnections').mockResolvedValue([]);
    vi.spyOn(api, 'otlp').mockResolvedValue(enabled);
    wrap(<ActivityPage />);
    expect(await screen.findByTestId('otlp-panel')).toBeTruthy();
  });
});
