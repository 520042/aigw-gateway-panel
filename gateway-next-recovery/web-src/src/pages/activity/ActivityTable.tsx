import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api } from '../../lib/api';
import type { RequestRecord } from '../../lib/types';
import { formatDate, milliseconds, money, numberOrUnknown, outputSpeed, sanitize, speedText, usageTotal } from '../../lib/format';
import { usePreferences } from '../../components/Preferences';
import { Badge, StatusBadge } from '../../components/UI';
import { Modal } from '../../components/Modal';
import { CopyValue } from '../../components/CopyValue';

export interface ActivityTableProps { records: RequestRecord[]; sources: { id: string; name: string; is_demo?: boolean }[]; compact?: boolean }
export function ActivityTable({ records, sources, compact = false }: ActivityTableProps) {
  const { t, language } = usePreferences();
  const [selected, setSelected] = useState<RequestRecord | null>(null);
  const sourceName = (id: string) => sources.find(source => source.id === id)?.name ?? id;
  const isDemo = (id: string) => sources.find(source => source.id === id)?.is_demo ?? id === 'demo-local';
  return <><div className="table-scroll activity-table" data-layout={compact ? 'compact' : 'full'} tabIndex={0} role="region" aria-label={t('activity')}><table><thead><tr>
    <th>{t('requestId')}</th><th>{t('model')}</th><th>{t('status')}</th><th>{t('duration')}</th>{!compact && <><th>{t('ttfb')}</th><th>{t('outputSpeed')}</th><th>{t('usage')}</th></>}<th>{t('created')}</th><th><span className="sr-only">{t('actions')}</span></th>
  </tr></thead><tbody>{records.map(record => <tr key={record.id}>
    <td data-column="request-id" data-label={t('requestId')}><code className="request-id" title={sanitize(record.id)}>{sanitize(record.id)}</code></td><td data-column="model" data-label={t('model')}><strong className="table-model">{sanitize(record.model)}</strong><span className="table-sub">{sanitize(sourceName(record.source_id))}</span>{record.agent && <Badge tone="accent">{sanitize(record.agent)}</Badge>}{record.purpose && <Badge tone="neutral">{sanitize(record.purpose)}</Badge>}{isDemo(record.source_id) && <Badge tone="warning">{t('demo')}</Badge>}</td>
    <td data-column="status" data-label={t('status')}><StatusBadge status={record.status} /><span className="table-sub">{record.status_code || t('unknown')}</span></td><td className="numeric" data-column="duration" data-label={t('duration')}>{milliseconds(record.duration_ms, t('unknown'))}</td>
    {!compact && <><td className="numeric" data-column="ttfb" data-label={t('ttfb')} title={record.ttfb_ms == null ? t('unknownFieldHint') : undefined}>{milliseconds(record.ttfb_ms, t('unknown'))}</td><td className="numeric" data-column="speed" data-label={t('outputSpeed')} title={t('outputSpeedHint')}>{speedText(outputSpeed(record), t('unknown'))}</td><td className="numeric" data-column="usage" data-label={t('usage')} title={usageTotal(record.usage, t('unknown')) === t('unknown') ? t('unknownFieldHint') : undefined}>{usageTotal(record.usage, t('unknown'))}</td></>}
    <td className="date-cell" data-column="created" data-label={t('created')}>{formatDate(record.created_at, language, t('unknown'))}</td><td data-column="actions" data-label={t('actions')}><button className="button button-small" onClick={() => setSelected(record)} aria-label={`${t('requestDetails')} ${sanitize(record.id)}`}>{t('showDetails')}</button></td>
  </tr>)}</tbody></table></div>{selected && <RequestDetails record={selected} onClose={() => setSelected(null)} />}</>;
}
export interface RequestDetailsProps { record: RequestRecord; onClose: () => void }
function RequestDetails({ record, onClose }: RequestDetailsProps) {
  const { t, language } = usePreferences();
  const attempts = useQuery({
    queryKey: ['request-attempts', record.id],
    queryFn: () => api.requestAttempts(record.id),
    retry: false,
  });
  const skips = useQuery({
    queryKey: ['request-skips', record.id],
    queryFn: () => api.requestSkips(record.id),
    retry: false,
  });
  const entries = [
    [t('sourceId'), sanitize(record.source_id)], [t('model'), sanitize(record.model)],
    // Opaque key id, never the token. `—` means an admin call or a probe.
    [t('clientKey'), record.key_id ? sanitize(record.key_id) : '—'],
    // The caller's own labels; `—` means it did not name one.
    [t('requestAgent'), record.agent ? sanitize(record.agent) : '—'],
    [t('requestPurpose'), record.purpose ? sanitize(record.purpose) : '—'],
    [t('httpStatus'), record.status_code || t('unknown')], [t('errorCode'), sanitize(record.error_code ?? '—')],
    [t('stream'), t(record.stream ? 'yes' : 'no')], [t('ttfb'), milliseconds(record.ttfb_ms, t('unknown'))],
    [t('duration'), milliseconds(record.duration_ms, t('unknown'))],
    [t('outputSpeed'), speedText(outputSpeed(record), t('unknown'))],
    [t('inputTokens'), numberOrUnknown(record.usage.input_tokens, t('unknown'))],
    [t('outputTokens'), numberOrUnknown(record.usage.output_tokens, t('unknown'))],
    // Only when the upstream split it out: a dash means "did not say", and 0
    // would claim the answer had no thinking at all.
    ...(record.usage.reasoning_tokens != null
      ? [[t('reasoningTokens'), numberOrUnknown(record.usage.reasoning_tokens, t('unknown'))] as const]
      : []),
    [t('totalTokens'), usageTotal(record.usage, t('unknown'))],
    // Only when the upstream said: a dash would read as "zero tokens cached".
    ...(record.usage.cache_read_tokens != null
      ? [[t('cacheReadTokens'), numberOrUnknown(record.usage.cache_read_tokens, t('unknown'))] as const]
      : []),
    ...(record.usage.cache_write_tokens != null
      ? [[t('cacheWriteTokens'), numberOrUnknown(record.usage.cache_write_tokens, t('unknown'))] as const]
      : []),
    // Only when a price was known: a dash here is "no price", not "$0.00".
    ...(record.cost_usd != null
      ? [[t('requestCost'), money(record.cost_usd, language, t('unknown'))] as const]
      : []),
    [t('created'), formatDate(record.created_at, language, t('unknown'))],
  ];
  return <Modal title={t('requestDetails')} onClose={onClose}><div className="modal-body stack"><CopyValue value={sanitize(record.id)} label={t('requestId')} />
    <section className="stack" data-testid="request-result">
      <h3>{t('resultSection')}</h3>
      <dl className="detail-list">{entries.map(([label, value]) => <div key={label}><dt>{label}</dt><dd>{value}</dd></div>)}</dl>
    </section>
    <section className="stack" data-testid="request-attempts">
      <h3>{t('attemptsSection')}</h3>
      {attempts.isPending
        ? <p className="hint">{t('loading')}</p>
        : attempts.isError
          ? <p className="hint" data-testid="attempts-error">{t('attemptsLoadFailed')}</p>
          : !attempts.data?.length
            ? <p className="hint" data-testid="attempts-empty">{t('attemptsNotRecorded')}</p>
            : <ol className="attempt-list">{attempts.data.map(attempt => <li key={attempt.position} data-testid={`attempt-${attempt.position}`}>
              <span className="group-position">{attempt.position + 1}</span>
              <Badge tone={attempt.status === 'success' ? 'good' : 'bad'}>{t(attempt.status === 'success' ? 'statusSuccess' : 'statusError')}</Badge>
              <code>{sanitize(attempt.source_id)}</code>
              {attempt.account_id && <span className="hint">{sanitize(attempt.account_id)}</span>}
              <span className="mono">{sanitize(attempt.model)}</span>
              <span className="hint">{attempt.status_code}{attempt.error_code ? ` · ${sanitize(attempt.error_code)}` : ''} · {milliseconds(attempt.duration_ms, t('unknown'))}</span>
            </li>)}</ol>}
    </section>
    <section className="stack" data-testid="request-skips">
      <h3>{t('skippedSection')}</h3>
      {skips.isError
        ? <p className="hint" data-testid="skips-error">{t('skipsLoadFailed')}</p>
        : skips.data?.length
          ? <ul className="attempt-list">{skips.data.map(skip => <li key={skip.position} data-testid={`skip-${skip.position}`}>
            <span className="group-position">{skip.position + 1}</span>
            <Badge tone="warning">{t(skip.reason === 'account_cooling' ? 'skipAccountCooling' : 'statusUnknown')}</Badge>
            <code>{sanitize(skip.source_id)}</code>
            <span className="hint">{sanitize(skip.account_id)}</span>
          </li>)}</ul>
          : <p className="hint">{t('attemptsNotRecorded')}</p>}
    </section>
    <p className="hint">{t('activityDesc')}</p>
  </div></Modal>;
}
