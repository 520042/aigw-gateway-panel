import { useState } from 'react';
import { Search } from 'lucide-react';
import { useRequests, useSources } from '../lib/queries';
import { usePreferences } from '../components/Preferences';
import { statusLabel } from '../i18n';
import { sanitize } from '../lib/format';
import { EmptyState, ErrorNotice, Loading, PageHeading, RefreshButton } from '../components/UI';
import { ActivityTable } from './activity/ActivityTable';

export function ActivityPage() {
  const { t } = usePreferences();
  const query = useRequests(); const sources = useSources();
  const [search, setSearch] = useState('');
  const [status, setStatus] = useState('');
  const statuses = [...new Set(query.data?.map(record => record.status))];
  const needle = search.toLocaleLowerCase().trim();
  const records = query.data?.filter(record => (!status || record.status === status) &&
    [record.id, record.model, record.source_id, sources.data?.find(source => source.id === record.source_id)?.name ?? ''].some(value => sanitize(value).toLocaleLowerCase().includes(needle))) ?? [];
  return <div className="page stack"><PageHeading title={t('activity')} description={t('activityDesc')}><RefreshButton refresh={() => { void query.refetch(); void sources.refetch(); }} busy={query.isFetching} /></PageHeading>
    {query.error && <ErrorNotice error={query.error} retry={() => { void query.refetch(); }} />}
    <section className="panel"><div className="filter-bar"><label className="search-field"><Search size={16} /><input aria-label={t('filterActivity')} placeholder={t('filterActivity')} value={search} onChange={event => setSearch(event.target.value)} /></label>
      <select aria-label={t('status')} value={status} onChange={event => setStatus(event.target.value)}><option value="">{t('allStatuses')}</option>{statuses.map(value => <option key={value} value={value}>{sanitize(statusLabel(value, t))}</option>)}</select></div>
      {query.isPending ? <Loading /> : records.length ? <ActivityTable records={records} sources={sources.data ?? []} /> : <EmptyState title={t(query.data?.length ? 'noMatches' : 'noActivity')} description={query.data?.length ? undefined : t('noActivityDesc')}>{(search || status) && <button className="button" onClick={() => { setSearch(''); setStatus(''); }}>{t('clearFilter')}</button>}</EmptyState>}
      <p className="table-footer hint">{t('activityRetention')}</p>
    </section>
  </div>;
}
