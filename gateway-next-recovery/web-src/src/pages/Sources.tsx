import { useState } from 'react';
import { Plus, Search } from 'lucide-react';
import { filterSources, type SourceFilter } from '../lib/sourceFilters';
import type { Source } from '../lib/types';
import { useSources } from '../lib/queries';
import { usePreferences } from '../components/Preferences';
import { EmptyState, ErrorNotice, Loading, PageHeading, RefreshButton, SuccessNotice } from '../components/UI';
import { SourceCard } from './sources/SourceCard';
import { SourceForm } from './sources/SourceForm';
import { RoutePanel } from './sources/RoutePanel';

export function SourcesPage() {
  const { t } = usePreferences();
  const query = useSources();
  const [editing, setEditing] = useState<Source | 'new' | null>(null);
  const [saved, setSaved] = useState(false);
  const [search, setSearch] = useState('');
  const [filter, setFilter] = useState<SourceFilter>('all');
  const visibleSources = filterSources(query.data ?? [], search, filter);
  function add() { setSaved(false); setEditing('new'); }
  return <div className="page stack"><PageHeading title={t('sources')} description={t('sourcesDesc')}>
    <RefreshButton refresh={() => { void query.refetch(); }} busy={query.isFetching} /><button className="button button-primary" onClick={add} data-testid="source-add"><Plus size={16} />{t('addSource')}</button></PageHeading>
    {saved && <SuccessNotice>{t('sourceSaved')}</SuccessNotice>}{query.error && <ErrorNotice error={query.error} retry={() => { void query.refetch(); }} />}
    {/* Stated once for the page instead of once per card. The same sentence
        about billed test calls was repeated verbatim on all four sources, which
        is four times the reading for one piece of information. */}
    {Boolean(query.data?.length) && <p className="hint">{t('upstreamWarning')}</p>}
    {Boolean(query.data?.length) && <section className="panel"><div className="filter-bar"><label className="search-field"><Search size={16} /><input aria-label={t('searchSources')} placeholder={t('searchSources')} value={search} onChange={event => setSearch(event.target.value)} /></label><select aria-label={t('status')} value={filter} onChange={event => setFilter(event.target.value as SourceFilter)}><option value="all">{t('allSources')}</option><option value="enabled">{t('enabledSources')}</option><option value="disabled">{t('disabledSources')}</option><option value="demo">{t('demoSources')}</option><option value="attention">{t('attentionSources')}</option></select></div><p className="hint" role="status">{t('sourceResults', { shown: visibleSources.length, total: query.data?.length ?? 0 })}</p></section>}
    {query.isPending ? <Loading /> : !query.data?.length ? <section className="panel"><EmptyState title={t('noSources')} description={t('noSourcesDesc')}><button className="button button-primary" onClick={add}><Plus size={16} />{t('addSource')}</button></EmptyState></section>
      : !visibleSources.length ? <section className="panel"><EmptyState title={t('noSourceMatches')}><button className="button" onClick={() => { setSearch(''); setFilter('all'); }}>{t('clearFilter')}</button></EmptyState></section>
      : <div className="source-grid">{visibleSources.map(source => <SourceCard key={source.id} source={source} onEdit={() => { setSaved(false); setEditing(source); }} />)}</div>}
    {editing && <SourceForm source={editing === 'new' ? undefined : editing} onClose={() => setEditing(null)} onSaved={() => { setEditing(null); setSaved(true); }} />}
    <RoutePanel />
  </div>;
}
