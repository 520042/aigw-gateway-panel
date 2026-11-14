import { useState } from 'react';
import type { RequestRecord, Source } from '../../lib/types';
import { formatDate, milliseconds, numberOrUnknown, sanitize } from '../../lib/format';
import { usePreferences } from '../../components/Preferences';
import { Badge, StatusBadge } from '../../components/UI';
import { Modal } from '../../components/Modal';
import { CopyValue } from '../../components/CopyValue';

export interface ActivityTableProps { records: RequestRecord[]; sources: Source[]; compact?: boolean }
export function ActivityTable({ records, sources, compact = false }: ActivityTableProps) {
  const { t, language } = usePreferences();
  const [selected, setSelected] = useState<RequestRecord | null>(null);
  const sourceName = (id: string) => sources.find(source => source.id === id)?.name ?? id;
  const isDemo = (id: string) => sources.find(source => source.id === id)?.is_demo ?? id === 'demo-local';
  return <><div className="table-scroll activity-table" data-layout={compact ? 'compact' : 'full'} tabIndex={0} role="region" aria-label={t('activity')}><table><thead><tr>
    <th>{t('requestId')}</th><th>{t('model')}</th><th>{t('status')}</th><th>{t('duration')}</th>{!compact && <><th>{t('ttfb')}</th><th>{t('usage')}</th></>}<th>{t('created')}</th><th><span className="sr-only">{t('actions')}</span></th>
  </tr></thead><tbody>{records.map(record => <tr key={record.id}>
    <td data-column="request-id" data-label={t('requestId')}><code className="request-id" title={sanitize(record.id)}>{sanitize(record.id)}</code></td><td data-column="model" data-label={t('model')}><strong className="table-model">{sanitize(record.model)}</strong><span className="table-sub">{sanitize(sourceName(record.source_id))}</span>{isDemo(record.source_id) && <Badge tone="warning">{t('demo')}</Badge>}</td>
    <td data-column="status" data-label={t('status')}><StatusBadge status={record.status} /><span className="table-sub">{record.status_code || t('unknown')}</span></td><td className="numeric" data-column="duration" data-label={t('duration')}>{milliseconds(record.duration_ms, t('unknown'))}</td>
    {!compact && <><td className="numeric" data-column="ttfb" data-label={t('ttfb')}>{milliseconds(record.ttfb_ms, t('unknown'))}</td><td className="numeric" data-column="usage" data-label={t('usage')}>{numberOrUnknown(record.usage.total_tokens, t('unknown'))}</td></>}
    <td className="date-cell" data-column="created" data-label={t('created')}>{formatDate(record.created_at, language, t('unknown'))}</td><td data-column="actions" data-label={t('actions')}><button className="button button-small" onClick={() => setSelected(record)} aria-label={`${t('requestDetails')} ${sanitize(record.id)}`}>{t('showDetails')}</button></td>
  </tr>)}</tbody></table></div>{selected && <RequestDetails record={selected} onClose={() => setSelected(null)} />}</>;
}
export interface RequestDetailsProps { record: RequestRecord; onClose: () => void }
function RequestDetails({ record, onClose }: RequestDetailsProps) {
  const { t, language } = usePreferences();
  const entries = [
    [t('sourceId'), sanitize(record.source_id)], [t('model'), sanitize(record.model)],
    // Opaque key id, never the token. `—` means an admin call or a probe.
    [t('clientKey'), record.key_id ? sanitize(record.key_id) : '—'],
    [t('httpStatus'), record.status_code || t('unknown')], [t('errorCode'), sanitize(record.error_code ?? '—')],
    [t('stream'), t(record.stream ? 'yes' : 'no')], [t('ttfb'), milliseconds(record.ttfb_ms, t('unknown'))],
    [t('duration'), milliseconds(record.duration_ms, t('unknown'))],
    [t('inputTokens'), numberOrUnknown(record.usage.input_tokens, t('unknown'))],
    [t('outputTokens'), numberOrUnknown(record.usage.output_tokens, t('unknown'))],
    [t('totalTokens'), numberOrUnknown(record.usage.total_tokens, t('unknown'))],
    [t('created'), formatDate(record.created_at, language, t('unknown'))],
  ];
  return <Modal title={t('requestDetails')} onClose={onClose}><div className="modal-body stack"><CopyValue value={sanitize(record.id)} label={t('requestId')} />
    <dl className="detail-list">{entries.map(([label, value]) => <div key={label}><dt>{label}</dt><dd>{value}</dd></div>)}</dl><p className="hint">{t('activityDesc')}</p>
  </div></Modal>;
}
