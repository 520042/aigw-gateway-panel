import { useMemo, useState } from 'react';
import { ChevronRight, Plus, Search } from 'lucide-react';
import { filterSources, type SourceFilter } from '../lib/sourceFilters';
import type { Provider, ProviderGroup, Source } from '../lib/types';
import { useProviderGroups, useProviders, useSources } from '../lib/queries';
import { usePreferences } from '../components/Preferences';
import { Badge, EmptyState, ErrorNotice, Loading, PageHeading, RefreshButton, SuccessNotice } from '../components/UI';
import { SourceCard } from './sources/SourceCard';
import { SourceForm } from './sources/SourceForm';
import { RoutePanel } from './sources/RoutePanel';
import { ProviderCard } from './sources/ProviderCard';
import { LoginDrawer } from './sources/LoginDrawer';
import { GrantPanel } from './sources/GrantPanel';
import { GROUP_LABEL, GROUP_HINT, PROVIDER_GROUPS, groupOf, providerCounts, providerPreset } from '../lib/providers';
import { pluginText } from '../lib/pluginFields';
import { sanitize } from '../lib/format';

/**
 * Collapse state for the "configured sources" block.
 *
 * Only a value the operator actually set is stored, so changing the default later
 * still affects browsers that never touched the toggle.
 */
const SOURCES_FOLD_KEY = 'gateway.configured-sources';

/**
 * At or below this many sources the block starts open.
 *
 * A new install has one or two sources; folding them behind a summary row would
 * make the page look empty and send the operator hunting. Past it the page grows
 * faster than it informs, and the summary is the better default.
 */
const SOURCES_FOLD_THRESHOLD = 3;

/**
 * How many platforms a category shows before offering "show all".
 *
 * The largest category holds 90 platforms. Rendering every card means the page
 * is 11000px tall and the operator scrolls past eighty rows they did not ask
 * for, which is the same "everything at once" problem the category rail was
 * meant to fix. Thirty is enough to see what a category contains, and the rest
 * is one click away — or zero clicks if they type in the search box.
 */
const CATALOGUE_PAGE = 30;

/**
 * The same cap on a phone, where a card is full width.
 *
 * Thirty cards at 390px is an 11000px page, and the operator scrolls through
 * nine screens to reach the routes panel below. Eight fills two or three screens
 * and the search box is right there for anything specific.
 */
const CATALOGUE_PAGE_NARROW = 8;

/** True when the layout is the single-column phone one. */
function isNarrow(): boolean {
  try {
    return window.matchMedia('(max-width: 760px)').matches;
  } catch {
    return false;
  }
}

function loadSourcesOpen(): boolean | null {
  try {
    const raw = window.localStorage.getItem(SOURCES_FOLD_KEY);
    if (raw === 'open') return true;
    if (raw === 'closed') return false;
    return null;
  } catch {
    return null;
  }
}

function saveSourcesOpen(open: boolean) {
  try {
    window.localStorage.setItem(SOURCES_FOLD_KEY, open ? 'open' : 'closed');
  } catch {
    // Storage refused: the toggle still works for this view.
  }
}

/**
 * Sources and the platform catalogue, in two levels.
 *
 * The page used to stack everything: every configured source expanded, then all
 * five platform groups expanded, then routes, then grants — 7400px of one flat
 * column where a category and its members were the same visual weight. Now the
 * category is a choice on the left and only that category's platforms are listed,
 * and the configured sources collapse into a summary.
 */
export function SourcesPage() {
  const { t, language } = usePreferences();
  const query = useSources();
  const providers = useProviders();
  const groups = useProviderGroups();
  const [editing, setEditing] = useState<Source | 'new' | null>(null);
  /** A catalogue entry the form should start from. */
  const [preset, setPreset] = useState<Provider | null>(null);
  const [saved, setSaved] = useState(false);
  const [search, setSearch] = useState('');
  const [filter, setFilter] = useState<SourceFilter>('all');
  const [sourcesOpen, setSourcesOpen] = useState<boolean | null>(loadSourcesOpen);
  const [login, setLogin] = useState<Provider | null>(null);
  // `null` means "no explicit choice yet", so the first category with platforms
  // is selected automatically and a fresh install never opens on an empty pane.
  const [group, setGroup] = useState<ProviderGroup | null>(null);
  // Reset per category: a "show all" in one category must not silently apply to
  // the next one, where it would hide nothing and confuse.
  const [showAll, setShowAll] = useState(false);
  const visibleSources = filterSources(query.data ?? [], search, filter);
  const catalogue = providers.data?.providers ?? [];
  const needle = search.trim().toLowerCase();

  // Which platform each existing source came from. A source created before the
  // field existed has no id, and counts nowhere — which is now a real answer,
  // because the form records the link whenever the operator picks a platform.
  const linkedByProvider = useMemo(() => {
    const counts = new Map<string, number>();
    for (const source of query.data ?? []) {
      const providerId = (source as Source & { provider_id?: string | null }).provider_id;
      if (!providerId) continue;
      counts.set(providerId, (counts.get(providerId) ?? 0) + 1);
    }
    return counts;
  }, [query.data]);

  const matchedProviders = useMemo(() => catalogue.filter(provider => !needle
    || provider.id.toLowerCase().includes(needle)
    || provider.name.default.toLowerCase().includes(needle)
    || (provider.name.translations?.[language === 'zh' ? 'zh-CN' : 'en'] ?? '').toLowerCase().includes(needle)), [catalogue, needle, language]);

  const grouped = useMemo(() => PROVIDER_GROUPS
    .map(entry => ({ group: entry, items: matchedProviders.filter(provider => groupOf(provider) === entry) })), [matchedProviders]);

  /**
   * Which category is showing.
   *
   * A search overrides the choice: if the operator typed a platform name they
   * want to see it, and reporting "no matches" while it sits in a collapsed lane
   * would be worse than moving the selection for them.
   */
  const activeGroup = useMemo<ProviderGroup | null>(() => {
    if (needle.length > 0) {
      const hit = grouped.find(entry => entry.items.length > 0);
      if (hit) return hit.group;
    }
    if (group) return group;
    const first = grouped.find(entry => entry.items.length > 0);
    return first?.group ?? null;
  }, [grouped, group, needle]);

  const activeItems = grouped.find(entry => entry.group === activeGroup)?.items ?? [];
  const pageSize = isNarrow() ? CATALOGUE_PAGE_NARROW : CATALOGUE_PAGE;
  const visibleItems = showAll ? activeItems : activeItems.slice(0, pageSize);
  const hiddenCount = activeItems.length - visibleItems.length;
  const counts = providerCounts(catalogue, new Set(linkedByProvider.keys()));
  const sourcesExpanded = sourcesOpen ?? ((query.data?.length ?? 0) <= SOURCES_FOLD_THRESHOLD);

  function toggleSources() {
    const next = !sourcesExpanded;
    setSourcesOpen(next);
    saveSourcesOpen(next);
  }
  function add(provider?: Provider) {
    setSaved(false);
    setPreset(provider ?? null);
    setEditing('new');
  }

  return <div className="page stack">
    <PageHeading title={t('sources')} description={t('sourcesDesc')}>
      <RefreshButton refresh={() => { void query.refetch(); void providers.refetch(); void groups.refetch(); }} busy={query.isFetching || providers.isFetching} />
      <button className="button button-primary" onClick={() => add()} data-testid="source-add"><Plus size={16} />{t('addSource')}</button>
    </PageHeading>
    {saved && <SuccessNotice>{t('sourceSaved')}</SuccessNotice>}
    {query.error && <ErrorNotice error={query.error} retry={() => { void query.refetch(); }} />}
    {providers.error && <ErrorNotice error={providers.error} retry={() => { void providers.refetch(); }} />}

    {catalogue.length > 0 && <section className="stat-grid-anchor" data-testid="provider-summary">
      <div className="provider-kpis">
        <div><strong>{counts.total}</strong><span>{t('providerKpiTotal')}</span></div>
        <div><strong>{counts.linked}</strong><span>{t('providerKpiLinked')}</span></div>
        <div><strong>{counts.driven}</strong><span>{t('providerKpiDriven')}</span></div>
        <div><strong>{query.data?.length ?? 0}</strong><span>{t('providerKpiSources')}</span></div>
      </div>
    </section>}

    {(Boolean(query.data?.length) || catalogue.length > 0) && <section className="panel">
      <div className="filter-bar">
        <label className="search-field"><Search size={16} /><input aria-label={t('searchSources')} placeholder={t('searchSources')} value={search} onChange={event => setSearch(event.target.value)} /></label>
        <select aria-label={t('status')} value={filter} onChange={event => setFilter(event.target.value as SourceFilter)}><option value="all">{t('allSources')}</option><option value="enabled">{t('enabledSources')}</option><option value="disabled">{t('disabledSources')}</option><option value="demo">{t('demoSources')}</option><option value="attention">{t('attentionSources')}</option></select>
      </div>
      <p className="hint" role="status">{t('sourceResults', { shown: visibleSources.length, total: query.data?.length ?? 0 })}</p>
    </section>}

    {query.isPending || providers.isPending ? <Loading /> : <>
      {/* Configured sources, collapsed once there are enough of them that the
          list itself becomes the page. */}
      {Boolean(query.data?.length) && <section className="stack" data-testid="configured-sources">
        <div className="section-heading">
          <button type="button" className="category-toggle" aria-expanded={sourcesExpanded} onClick={toggleSources} data-testid="configured-toggle">
            <span className={sourcesExpanded ? 'category-chevron open' : 'category-chevron'} aria-hidden="true">▸</span>
            <h2>{t('configuredSources')}</h2>
            <Badge tone="neutral">{query.data?.length ?? 0}</Badge>
          </button>
          {!sourcesExpanded && <span className="hint">{t('configuredFoldedHint')}</span>}
        </div>
        {sourcesExpanded && (!visibleSources.length
          ? <section className="panel"><EmptyState title={t('noSourceMatches')}><button className="button" onClick={() => { setSearch(''); setFilter('all'); }}>{t('clearFilter')}</button></EmptyState></section>
          : <div className="source-grid">{visibleSources.map(source => <SourceCard key={source.id} source={source} onEdit={() => { setSaved(false); setPreset(null); setEditing(source); }} />)}</div>)}
      </section>}

      {/* The catalogue in two levels: choose a category, then pick a platform
          inside it. */}
      {catalogue.length > 0 && <section className="stack" data-testid="provider-catalogue">
        <div className="section-heading"><h2>{t('providerCatalogue')}</h2><span className="hint">{t('providerCatalogueHint')}</span></div>
        {!matchedProviders.length
          ? <section className="panel"><EmptyState title={t('noProviderMatches')}><button className="button" onClick={() => setSearch('')}>{t('clearFilter')}</button></EmptyState></section>
          : <div className="catalogue">
            <nav className="catalogue-groups" aria-label={t('providerCategories')} data-testid="catalogue-groups">
              {grouped.map(({ group: entry, items }) => {
                const recorded = groups.data?.find(count => count.group === entry)?.count;
                const linked = items.reduce((total, provider) => total + (linkedByProvider.get(provider.id) ?? 0), 0);
                return <button
                  key={entry}
                  type="button"
                  className={`catalogue-group${entry === activeGroup ? ' active' : ''}`}
                  aria-current={entry === activeGroup ? 'true' : undefined}
                  data-testid={`catalogue-group-${entry}`}
                  onClick={() => { setGroup(entry); setShowAll(false); setSearch(''); }}
                >
                  <span className="catalogue-group-label">
                    <strong>{t(GROUP_LABEL[entry])}</strong>
                    <span className="hint">{t(GROUP_HINT[entry])}</span>
                  </span>
                  <span className="catalogue-group-count">
                    {linked > 0 && <Badge tone="accent">{t('providerLinkedCount', { count: linked })}</Badge>}
                    <Badge tone="neutral">{t('providerCategoryCount', { count: recorded ?? items.length })}</Badge>
                    <ChevronRight size={15} className="catalogue-group-arrow" aria-hidden="true" />
                  </span>
                </button>;
              })}
            </nav>
            <div className="catalogue-items">
              {activeGroup && <div className="section-heading">
                <h3>{t(GROUP_LABEL[activeGroup])}</h3>
                <span className="hint">{t('catalogueShown', { count: activeItems.length })}</span>
              </div>}
              <div className="provider-grid">{visibleItems.map(provider =>
                <ProviderCard key={provider.id} provider={provider} linkedSources={linkedByProvider.get(provider.id) ?? 0}
                  onLogin={() => setLogin(provider)} onAdd={() => add(provider)} />)}</div>
              {hiddenCount > 0 && <div className="catalogue-more">
                <button className="button" data-testid="catalogue-show-all" onClick={() => setShowAll(true)}>
                  {t('catalogueShowAll', { hidden: hiddenCount, total: activeItems.length })}
                </button>
              </div>}
            </div>
          </div>}
        {providers.data?.skipped.length ? <section className="panel">
          <h3>{t('providerSkipped', { count: providers.data.skipped.length })}</h3>
          <ul className="plugin-skipped">{providers.data.skipped.map(entry =>
            <li key={`${entry.manifest}-${entry.code}`}><code>{sanitize(entry.manifest)}</code><span className="hint">{sanitize(entry.code)}</span></li>)}</ul>
        </section> : null}
      </section>}

      {!catalogue.length && !providers.error && !query.data?.length && <section className="panel">
        <EmptyState title={t('noSources')} description={t('noSourcesDesc')}>
          <button className="button button-primary" onClick={() => add()}><Plus size={16} />{t('addSource')}</button>
        </EmptyState>
      </section>}
    </>}

    {editing && <SourceForm source={editing === 'new' ? undefined : editing} preset={editing === 'new' && preset ? providerPreset(preset, language) : undefined} onClose={() => { setEditing(null); setPreset(null); }} onSaved={() => { setEditing(null); setPreset(null); setSaved(true); }} />}
    {login && <LoginDrawer provider={login} name={pluginText(login.name, language, login.id)}
      onClose={() => setLogin(null)}
      onAuthorized={() => { setLogin(null); setSaved(true); void query.refetch(); }} />}
    <GrantPanel />
    <RoutePanel />
  </div>;
}

export { GROUP_LABEL };
