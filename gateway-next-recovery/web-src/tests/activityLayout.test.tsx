// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { cleanup, render, screen, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import userEvent from '@testing-library/user-event';
import { PreferencesProvider } from '../src/components/Preferences';
import { ActivityTable } from '../src/pages/activity/ActivityTable';
import { api } from '../src/lib/api';
import { preferenceKeys, type Language } from '../src/lib/preferences';
import type { RequestRecord } from '../src/lib/types';
import { en } from '../src/i18n/en';
import { zh } from '../src/i18n/zh';

const record: RequestRecord = {
  id: 'request-one', source_id: 'source-one', model: 'model-one', key_id: null, status: 'success',
  status_code: 200, error_code: null, stream: true, ttfb_ms: 17,
  duration_ms: 345, usage: { total_tokens: 123 }, created_at: 1735689600000, agent: null, purpose: null, cost_usd: null,
};
const source = { id: 'source-one', name: 'Upstream', is_demo: false };
const fullColumns = ['request-id', 'model', 'status', 'duration', 'ttfb', 'speed', 'usage', 'created', 'actions'];
const compactColumns = ['request-id', 'model', 'status', 'duration', 'created', 'actions'];
const storageDescriptor = Object.getOwnPropertyDescriptor(window, 'localStorage');
const dialogDescriptors = Object.getOwnPropertyDescriptors(HTMLDialogElement.prototype);
let language: Language;

function mount(compact = false, records = [record], sources = [source]) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider><ActivityTable records={records} sources={sources} compact={compact} /></PreferencesProvider></QueryClientProvider>);
}

beforeEach(() => {
  language = 'zh';
  vi.spyOn(api, 'requestAttempts').mockResolvedValue([]);
  vi.spyOn(api, 'requestSkips').mockResolvedValue([]);
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: { getItem: (key: string) => key === preferenceKeys.language ? language : null, setItem: vi.fn() },
  });
  Object.defineProperties(HTMLDialogElement.prototype, {
    showModal: { configurable: true, value: function (this: HTMLDialogElement) { this.setAttribute('open', ''); } },
    close: { configurable: true, value: function (this: HTMLDialogElement) { this.removeAttribute('open'); } },
  });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  for (const method of ['showModal', 'close'] as const) {
    if (dialogDescriptors[method]) Object.defineProperty(HTMLDialogElement.prototype, method, dialogDescriptors[method]);
    else Reflect.deleteProperty(HTMLDialogElement.prototype, method);
  }
  if (storageDescriptor) Object.defineProperty(window, 'localStorage', storageDescriptor);
});

it.each([
  ['zh', false], ['en', false], ['zh', true], ['en', true],
] as const)('renders translated per-cell labels and matching semantic columns (%s, compact=%s)', (locale, compact) => {
  language = locale;
  const messages = locale === 'zh' ? zh : en;
  mount(compact);
  const region = screen.getByRole('region', { name: messages.activity });
  expect(region.getAttribute('data-layout')).toBe(compact ? 'compact' : 'full');
  const table = within(region).getByRole('table');
  const headers = within(table).getAllByRole('columnheader');
  const rows = within(table).getAllByRole('row');
  expect(rows).toHaveLength(2);
  const cells = within(rows[1]).getAllByRole('cell');
  const labels = [messages.requestId, messages.model, messages.status, messages.duration,
    ...(!compact ? [messages.ttfb, messages.outputSpeed, messages.usage] : []), messages.created, messages.actions];
  expect(cells.map(cell => cell.getAttribute('data-column'))).toEqual(compact ? compactColumns : fullColumns);
  expect(cells.map(cell => cell.getAttribute('data-label'))).toEqual(labels);
  expect(headers.map(header => header.textContent)).toEqual(labels);
  expect(cells.find(cell => cell.dataset.column === 'duration')?.textContent).toBe('345 ms');
  if (!compact) {
    expect(cells.find(cell => cell.dataset.column === 'ttfb')?.textContent).toBe('17 ms');
    // The fixture reports total_tokens only: a speed over no output count is
    // the unknown placeholder, never "0.0 tok/s".
    expect(cells.find(cell => cell.dataset.column === 'speed')?.textContent).toBe(messages.unknown);
    expect(cells.find(cell => cell.dataset.column === 'usage')?.textContent).toBe('123');
  }
});

it.each([false, true])('retains long values and keyboard access to the real details dialog (compact=%s)', async compact => {
  const user = userEvent.setup();
  const longRecord = { ...record, id: 'request'.repeat(50), model: 'model'.repeat(70) };
  const longSource = { ...source, name: 'upstream'.repeat(60), is_demo: true };
  mount(compact, [longRecord], [longSource]);
  const cells = within(screen.getByRole('table')).getAllByRole('cell');
  expect(cells.find(cell => cell.dataset.column === 'request-id')?.textContent).toBe(longRecord.id);
  const model = cells.find(cell => cell.dataset.column === 'model')!;
  expect(within(model).getByText(longRecord.model)).toBeTruthy();
  expect(within(model).getByText(longSource.name)).toBeTruthy();
  expect(within(model).getByText(zh.demo)).toBeTruthy();
  const button = screen.getByRole('button', { name: `${zh.requestDetails} ${longRecord.id}` });
  expect(button.closest('td')?.dataset.column).toBe('actions');
  await user.tab();
  await user.tab();
  expect(document.activeElement).toBe(button);
  await user.keyboard('{Enter}');
  const dialog = screen.getByRole('dialog', { name: zh.requestDetails });
  expect(within(dialog).getByText(longRecord.id)).toBeTruthy();
  expect(within(dialog).getByText(longRecord.model)).toBeTruthy();
  await user.click(within(dialog).getByRole('button', { name: zh.close }));
  expect(screen.queryByRole('dialog')).toBeNull();
});

it('shows the reasoning split only when the upstream reported one', async () => {
  const user = userEvent.setup();
  const thinking = { ...record, usage: { ...record.usage, output_tokens: 40, reasoning_tokens: 12 } };
  mount(false, [thinking]);
  await user.click(screen.getByRole('button', { name: `${zh.requestDetails} ${record.id}` }));
  const dialog = await screen.findByRole('dialog', { name: zh.requestDetails });
  expect(within(dialog).getByText(zh.reasoningTokens).parentElement?.textContent).toContain('12');
  await user.click(within(dialog).getByRole('button', { name: zh.close }));
  cleanup();

  // The plain fixture reports no split: the row is absent rather than showing
  // "0", which would claim the answer contained no thinking at all.
  mount(false, [record]);
  await user.click(screen.getByRole('button', { name: `${zh.requestDetails} ${record.id}` }));
  const second = await screen.findByRole('dialog', { name: zh.requestDetails });
  expect(within(second).queryByText(zh.reasoningTokens)).toBeNull();
});

it('shows each outbound attempt in the request details', async () => {
  const user = userEvent.setup();
  vi.spyOn(api, 'requestAttempts').mockResolvedValue([
    { request_id: record.id, position: 0, source_id: 'source-one', account_id: 'sub_a', model: 'model-one', status: 'error', status_code: 429, error_code: 'upstream_rate_limited', duration_ms: 12, created_at: 1 },
    { request_id: record.id, position: 1, source_id: 'source-one', account_id: 'sub_b', model: 'model-one', status: 'success', status_code: 200, error_code: null, duration_ms: 34, created_at: 2 },
  ]);
  vi.spyOn(api, 'requestSkips').mockResolvedValue([
    { request_id: record.id, position: 0, source_id: 'source-one', account_id: 'sub_cool', reason: 'account_cooling', created_at: 1 },
  ]);
  mount();
  await user.click(screen.getByRole('button', { name: `${zh.requestDetails} ${record.id}` }));
  // The dialog separates the final outcome, real attempts and never-sent
  // candidates; a failed attempt is not presented as the request's result.
  expect(await screen.findByTestId('request-result')).toBeTruthy();
  expect(screen.getByRole('heading', { name: zh.resultSection })).toBeTruthy();
  expect(screen.getByRole('heading', { name: zh.attemptsSection })).toBeTruthy();
  expect(screen.getByRole('heading', { name: zh.skippedSection })).toBeTruthy();
  const skip = await screen.findByTestId('skip-0');
  expect(skip.textContent).toContain('sub_cool');
  const first = await screen.findByTestId('attempt-0');
  expect(first.textContent).toContain('sub_a');
  expect(first.textContent).toContain('upstream_rate_limited');
  const second = screen.getByTestId('attempt-1');
  expect(second.textContent).toContain('sub_b');
  expect(second.textContent).toContain('200');
});

it('keeps translated labels for unknown metrics and a long missing-source ID', () => {
  language = 'en';
  const missingSource = 'missing-source'.repeat(50);
  mount(false, [{ ...record, source_id: missingSource, ttfb_ms: null, usage: {} }], []);
  const cells = within(screen.getByRole('table')).getAllByRole('cell');
  const model = cells.find(cell => cell.dataset.column === 'model')!;
  expect(within(model).getByText(missingSource)).toBeTruthy();
  for (const [column, label] of [['ttfb', en.ttfb], ['usage', en.usage]]) {
    const cell = cells.find(cell => cell.dataset.column === column)!;
    expect(cell.dataset.label).toBe(label);
    expect(cell.textContent).toBe(en.unknown);
  }
});

it('shows the cost only when a price was known', async () => {
  const user = userEvent.setup();
  language = 'en';
  mount(false, [
    { ...record, id: 'req_priced', cost_usd: 0.0021 },
    { ...record, id: 'req_unpriced', cost_usd: null },
  ]);
  await user.click(screen.getByRole('button', { name: `${en.requestDetails} req_priced` }));
  const details = await screen.findByRole('dialog');
  expect(within(details).getByText(en.requestCost)).toBeTruthy();
  expect(within(details).getByText('$0.0021')).toBeTruthy();
  await user.click(within(details).getByRole('button', { name: en.close }));
  // An unpriced record grows no row: a dash would read as a zero-cost call.
  await user.click(screen.getByRole('button', { name: `${en.requestDetails} req_unpriced` }));
  const silent = await screen.findByRole('dialog');
  expect(within(silent).queryByText(en.requestCost)).toBeNull();
});

it('shows the caller agent and purpose next to the model, and in the details', async () => {
  const user = userEvent.setup();
  language = 'en';
  mount(false, [{ ...record, agent: 'zcode', purpose: 'cache_keepalive' }]);
  const cells = within(screen.getByRole('table')).getAllByRole('cell');
  const model = cells.find(cell => cell.dataset.column === 'model')!;
  expect(within(model).getByText('zcode')).toBeTruthy();
  expect(within(model).getByText('cache_keepalive')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: `${en.requestDetails} ${record.id}` }));
  const details = await screen.findByRole('dialog');
  expect(within(details).getByText(en.requestAgent)).toBeTruthy();
  expect(within(details).getByText('zcode')).toBeTruthy();
  expect(within(details).getByText(en.requestPurpose)).toBeTruthy();
});

it('shows cache counters only when the upstream reported them', async () => {
  const user = userEvent.setup();
  language = 'en';
  mount(false, [
    { ...record, id: 'req_cache', usage: { total_tokens: 123, cache_read_tokens: 40, cache_write_tokens: 8 } },
    { ...record, id: 'req_silent', usage: { total_tokens: 123 } },
  ]);
  await user.click(screen.getByRole('button', { name: `${en.requestDetails} req_cache` }));
  const details = await screen.findByRole('dialog');
  expect(within(details).getByText(en.cacheReadTokens)).toBeTruthy();
  expect(within(details).getByText('40')).toBeTruthy();
  expect(within(details).getByText(en.cacheWriteTokens)).toBeTruthy();
  expect(within(details).getByText('8')).toBeTruthy();
  await user.click(within(details).getByRole('button', { name: en.close }));
  // A record whose upstream said nothing must not grow the two rows: a dash
  // there would read as "zero tokens cached", which is a claim nobody made.
  await user.click(screen.getByRole('button', { name: `${en.requestDetails} req_silent` }));
  const silent = await screen.findByRole('dialog');
  expect(within(silent).queryByText(en.cacheReadTokens)).toBeNull();
});
