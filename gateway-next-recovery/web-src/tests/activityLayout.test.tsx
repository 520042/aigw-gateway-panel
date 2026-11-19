// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { PreferencesProvider } from '../src/components/Preferences';
import { ActivityTable } from '../src/pages/activity/ActivityTable';
import { preferenceKeys, type Language } from '../src/lib/preferences';
import type { RequestRecord, Source } from '../src/lib/types';
import { en } from '../src/i18n/en';
import { zh } from '../src/i18n/zh';

const record: RequestRecord = {
  id: 'request-one', source_id: 'source-one', model: 'model-one', key_id: null, status: 'success',
  status_code: 200, error_code: null, stream: true, ttfb_ms: 17,
  duration_ms: 345, usage: { total_tokens: 123 }, created_at: 1735689600000,
};
const source: Source = {
  id: 'source-one', name: 'Upstream', base_url: 'https://example.com/v1',
  auth_kind: 'none', plugin_id: 'openai-compatible', enabled: true, allow_private: false, is_demo: false,
  models: ['model-one'], has_secret: false, status: 'untested', last_error: null, updated_at: 0,
};
const fullColumns = ['request-id', 'model', 'status', 'duration', 'ttfb', 'usage', 'created', 'actions'];
const compactColumns = ['request-id', 'model', 'status', 'duration', 'created', 'actions'];
const storageDescriptor = Object.getOwnPropertyDescriptor(window, 'localStorage');
const dialogDescriptors = Object.getOwnPropertyDescriptors(HTMLDialogElement.prototype);
let language: Language;

function mount(compact = false, records = [record], sources = [source]) {
  return render(<PreferencesProvider><ActivityTable records={records} sources={sources} compact={compact} /></PreferencesProvider>);
}

beforeEach(() => {
  language = 'zh';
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
    ...(!compact ? [messages.ttfb, messages.usage] : []), messages.created, messages.actions];
  expect(cells.map(cell => cell.getAttribute('data-column'))).toEqual(compact ? compactColumns : fullColumns);
  expect(cells.map(cell => cell.getAttribute('data-label'))).toEqual(labels);
  expect(headers.map(header => header.textContent)).toEqual(labels);
  expect(cells.find(cell => cell.dataset.column === 'duration')?.textContent).toBe('345 ms');
  if (!compact) {
    expect(cells.find(cell => cell.dataset.column === 'ttfb')?.textContent).toBe('17 ms');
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

