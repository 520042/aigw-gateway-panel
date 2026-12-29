import { useEffect, useState } from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { Download, Search } from 'lucide-react';
import { api } from '../lib/api';
import { queryKeys, useProviderConnections, useRequests } from '../lib/queries';
import { usePreferences } from '../components/Preferences';
import { statusLabel } from '../i18n';
import { sanitize } from '../lib/format';
import { EmptyState, ErrorNotice, Loading, PageHeading, RefreshButton } from '../components/UI';
import { ActivityTable } from './activity/ActivityTable';
import { LiveRequests } from './activity/LiveRequests';
import { OtlpPanel } from './activity/OtlpPanel';
import { useRequestStream } from '../lib/progressStream';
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
const PAGE_OPTIONS = [20, 40, 60] as const;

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
  const [pageSizeState, setPageSize] = useState<number>(20);
  const [showAll, setShowAll] = useState(false);
  // Live progress is opt-in: the stream holds a connection open, and most
  // visits are looking at history. Turning it on shows what is running and what
  // just finished above the table.
  const [live, setLive] = useState(false);
  const stream = useRequestStream(live);
  const queryClient = useQueryClient();
  // The stream says a request finished; the table below still shows the list
  // fetched before it did. Refetch on each new completion while the panel is
  // watching, so the two halves of the page never disagree about what exists.
  const latestFinished = stream.snapshot?.recent[0]?.id ?? '';
  useEffect(() => {
    if (!live || !latestFinished) return;
    void queryClient.invalidateQueries({ queryKey: queryKeys.requests });
  }, [live, latestFinished, queryClient]);
  // The table shows the first 200 rows at most; the CSV is the whole log, which
  // is the point of exporting. The browser's download path handles the file —
  // it is a Blob, never a React state string.
  const exportCsv = useMutation({
    mutationFn: () => api.requestsCsv(),
    onSuccess: blob => {
      const url = URL.createObjectURL(blob);
      const link = document.createElement('a');
      link.href = url;
      link.download = 'requests.csv';
      document.body.append(link);
      link.click();
      link.remove();
      URL.revokeObjectURL(url);
    },
  });
  // A hook, not a render-time read: rotating a phone changes the answer without
  // React re-rendering, and the page would keep the desktop cap.
  const narrow = useNarrowLayout();
  const cards = useMediaQuery(CARD_QUERY);
  const compact = useMediaQuery(COMPACT_QUERY) && !cards;
  const statuses = [...new Set(query.data?.map(record => record.status))];
  const needle = search.toLocaleLowerCase().trim();
  const records = query.data?.filter(record => (!status || record.status === status) &&
    [record.id, record.model, record.source_id, sources.data?.find(source => source.id === record.source_id)?.name ?? ''].some(value => sanitize(value).toLocaleLowerCase().includes(needle))) ?? [];
  const pageSize = Math.min(pageSizeState, narrow ? 20 : cards ? 20 : compact ? 40 : 60);
  const shown = showAll ? records : records.slice(0, pageSize);
  // A filter change should not leave the list pinned open from a previous
  // filter's "show all", so any change to the query resets it.
  const hidden = records.length - shown.length;
  return <div className="page stack"><PageHeading title={t('activity')} description={t('activityDesc')}>
    <button type="button" className="button" aria-pressed={live} data-testid="activity-live-toggle"
      title={stream.state === 'reconnecting' ? t('liveReconnecting') : t('liveHint')}
      onClick={() => setLive(value => !value)}>
      <span className={`live-toggle-dot live-toggle-${stream.state}`} aria-hidden="true" />
      {live ? t('liveOn') : t('liveOff')}
    </button>
    <button type="button" className="button" data-testid="activity-export-csv"
      disabled={exportCsv.isPending || !query.data?.length}
      title={t('activityExportCsvHint')} onClick={() => exportCsv.mutate()}>
      <Download size={15} />{t('activityExportCsv')}
    </button>
    <RefreshButton refresh={() => { void query.refetch(); void sources.refetch(); }} busy={query.isFetching} />
  </PageHeading>
    {query.error && <ErrorNotice error={query.error} retry={() => { void query.refetch(); }} />}
    {exportCsv.error && <ErrorNotice error={exportCsv.error} />}
    {live && <LiveRequests snapshot={stream.snapshot} sources={sources.data ?? []}
      state={stream.state} receivedAt={stream.receivedAt} />}
    <OtlpPanel />
    <section className="panel"><div className="filter-bar"><label className="search-field"><Search size={16} /><input aria-label={t('filterActivity')} placeholder={t('filterActivity')} value={search} onChange={event => { setSearch(event.target.value); setShowAll(false); }} /></label>
      <select aria-label={t('status')} value={status} onChange={event => { setStatus(event.target.value); setShowAll(false); }}><option value="">{t('allStatuses')}</option>{statuses.map(value => <option key={value} value={value}>{sanitize(statusLabel(value, t))}</option>)}</select>
      {/* Row cap: a pure state change, so switching 20/40/60 never reloads the
          page or refetches the list. The effective cap is lowered on narrow
          layouts where a row is a card (see pageSize above). */}
      <label className="page-size-field"><span className="hint">{t('activityRows')}</span>
        <select aria-label={t('activityRows')} data-testid="activity-page-size"
          value={pageSizeState} onChange={event => { setPageSize(Number(event.target.value)); setShowAll(false); }}>
          {PAGE_OPTIONS.map(option => <option key={option} value={option}>{option}</option>)}
        </select>
      </label></div>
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
