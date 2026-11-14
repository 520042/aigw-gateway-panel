import { Activity, Database, LockKeyhole, Server } from 'lucide-react';
import type { UseQueryResult } from '@tanstack/react-query';
import type { Health } from '../../lib/types';
import { sanitize } from '../../lib/format';
import { statusLabel } from '../../i18n';
import { usePreferences } from '../../components/Preferences';
import { Badge, ErrorNotice, Loading } from '../../components/UI';
export function HealthPanel({ query }: { query: UseQueryResult<Health, Error> }) {
  const { t } = usePreferences();
  const health = query.data;
  return <section className="panel health-panel"><div className="section-heading"><h2>{t('health')}</h2>{health && <Badge tone={query.error ? 'bad' : 'good'}>{t(query.error ? 'offline' : 'online')}</Badge>}</div>
    {query.isPending && <Loading />}{query.error && <ErrorNotice error={query.error} retry={() => { void query.refetch(); }} />}
    {health && <><dl className="health-list">
      <div><dt><Server size={15} />{t('version')}</dt><dd className="mono">{health.version}</dd></div>
      <div><dt><Activity size={15} />{t('mode')}</dt><dd>{statusLabel(health.mode, t)}</dd></div>
      <div><dt><Database size={15} />{t('database')}</dt><dd>{statusLabel(health.database, t)}</dd></div>
      <div><dt><LockKeyhole size={15} />{t('encryption')}</dt><dd>{statusLabel(health.encryption, t)}</dd></div>
      <div><dt>{t('adminAuth')}</dt><dd>{t(health.admin_auth_required ? 'required' : 'optional')}</dd></div>
      <div><dt>{t('clientAuth')}</dt><dd>{t(health.data_auth_required ? 'required' : 'optional')}</dd></div>
    </dl><div className="runtime-notes"><h3>{t('limitations')}</h3>{health.limitations.length ? <ul>{health.limitations.map((note, index) => <li key={`${index}-${note}`}>{sanitize(statusLabel(note, t))}</li>)}</ul> : <p>{t('noLimitations')}</p>}</div></>}
  </section>;
}
