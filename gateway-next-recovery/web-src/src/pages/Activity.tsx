import { useState } from 'react';
import { Search } from 'lucide-react';
import { useProviderConnections, useRequests } from '../lib/queries';
import { usePreferences } from '../components/Preferences';
import { statusLabel } from '../i18n';
import { sanitize } from '../lib/format';
import { EmptyState, ErrorNotice, Loading, PageHeading, RefreshButton } from '../components/UI';
import { ActivityTable } from './activity/ActivityTable';
import { PluginPanels } from './plugins/PluginPanel';
import { useMediaQuery, useNarrowLayout } from '../lib/useMediaQuery';

/**
 * Rows rendered at once.
 *
 * The API returns up to 200 records. The table collapses to one card per row on a
 * phone, so 200 of them is a 21000px page — thirteen screens of scrolling before
 * the footer, and the earlier rows become unreachable. Twenty shows the recent
 * shape of traffic; search and the status filter reach anything older, which is
 * what they are for. Desktop gets a larger cap because the rows are compact.
 */
const PAGE_DESKTOP = 60;
const PAGE_MEDIUM = 40;
const PAGE_NARROW = 20;

/// Two layout thresholds, matching features.css: below 1100px the table drops
/// TTFB/usage (the details dialog still has both), and below 900px it becomes
/// one card per request.
const COMPACT_QUERY = '(max-width: 1100px)';
const CARD_QUERY = '(max-width: 900px)';

export function ActivityPage() {
  const { t } = usePreferences();
  const query = useRequests(); const connections = useProviderConnections();
  const sources = { data: connections.data?.map(connection => ({ id: connection.id, name: connection.display_name, is_demo: false })), refetch: connections.refetch, isFetching: connections.isFetching };
  const [search, setSearch] = useState('');
  const [status, setStatus] = useState('');
  const [showAll, setShowAll] = useState(false);
  // A hook, not a render-time read: rotating a phone changes the answer without
  // React re-rendering, and the page would keep the desktop cap.
  const narrow = useNarrowLayout();
  const cards = useMediaQuery(CARD_QUERY);
  const compact = useMediaQuery(COMPACT_QUERY) && !cards;
  const statuses = [...new Set(query.data?.map(record => record.status))];
  const needle = search.toLocaleLowerCase().trim();
  const records = query.data?.filter(record => (!status || record.status === status) &&
    [record.id, record.model, record.source_id, sources.data?.find(source => source.id === record.source_id)?.name ?? ''].some(value => sanitize(value).toLocaleLowerCase().includes(needle))) ?? [];
  const pageSize = narrow ? PAGE_NARROW : cards ? PAGE_NARROW : compact ? PAGE_MEDIUM : PAGE_DESKTOP;
  const shown = showAll ? records : records.slice(0, pageSize);
  // A filter change should not leave the list pinned open from a previous
  // filter's "show all", so any change to the query resets it.
  const hidden = records.length - shown.length;
  return <div className="page stack"><PageHeading title={t('activity')} description={t('activityDesc')}><RefreshButton refresh={() => { void query.refetch(); void sources.refetch(); }} busy={query.isFetching} /></PageHeading>
    {query.error && <ErrorNotice error={query.error} retry={() => { void query.refetch(); }} />}
    <section className="panel"><div className="filter-bar"><label className="search-field"><Search size={16} /><input aria-label={t('filterActivity')} placeholder={t('filterActivity')} value={search} onChange={event => { setSearch(event.target.value); setShowAll(false); }} /></label>
      <select aria-label={t('status')} value={status} onChange={event => { setStatus(event.target.value); setShowAll(false); }}><option value="">{t('allStatuses')}</option>{statuses.map(value => <option key={value} value={value}>{sanitize(statusLabel(value, t))}</option>)}</select></div>
      {query.isPending ? <Loading /> : records.length ? <>
        <ActivityTable records={shown} sources={sources.data ?? []} compact={compact} />
        {hidden > 0 && <div className="catalogue-more">
          <button className="button button-small" data-testid="activity-show-all" onClick={() => setShowAll(true)}>
            {t('catalogueShowAll', { hidden, total: records.length })}
          </button>
        </div>}
      </> : <EmptyState title={t(query.data?.length ? 'noMatches' : 'noActivity')} description={query.data?.length ? undefined : t('noActivityDesc')}>{(search || status) && <button className="button" onClick={() => { setSearch(''); setStatus(''); }}>{t('clearFilter')}</button>}</EmptyState>}
      <p className="table-footer hint">{t('activityRetention')}</p>
    </section>
    <PluginPanels slot="usage" />
  </div>;
}
