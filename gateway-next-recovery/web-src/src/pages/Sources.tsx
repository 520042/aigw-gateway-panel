import { useMemo, useState } from 'react';
import { Network, Plus, Search } from 'lucide-react';
import { filterSources, type SourceFilter } from '../lib/sourceFilters';
import type { Provider, ProviderGroup, Source } from '../lib/types';
import { useProviderGroups, useProviders, useSources } from '../lib/queries';
import { usePreferences } from '../components/Preferences';
import { Badge, EmptyState, ErrorNotice, Loading, PageHeading, RefreshButton, SuccessNotice } from '../components/UI';
import { SourceCard } from './sources/SourceCard';
import { SourceForm } from './sources/SourceForm';
import { CustomEndpointDrawer } from './sources/CustomEndpointDrawer';
import { RoutePanel } from './sources/RoutePanel';
import { LoginDrawer } from './sources/LoginDrawer';
import { GrantPanel } from './sources/GrantPanel';
import { AddSourceDrawer } from './sources/AddSourceDrawer';
import { Collapse } from '../components/Collapse';
import { groupOf, providerCounts, providerPreset } from '../lib/providers';
import { useNarrowLayout } from '../lib/useMediaQuery';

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
 * The sources this deployment actually has.
 *
 * The platform catalogue used to live here as well, stacked under the configured
 * list. That made the page answer two questions at once and offered the same
 * choice three times — a category rail, a card per platform, and a platform
 * dropdown inside the add form. Browsing 157 platforms is a *creation* activity,
 * so it moved into the add drawer; this page answers only "what do I have, and is
 * it healthy".
 */
export function SourcesPage() {
  const { t, language } = usePreferences();
  const query = useSources();
  const providers = useProviders();
  const groups = useProviderGroups();
  const narrow = useNarrowLayout();
  const [editing, setEditing] = useState<Source | 'new' | null>(null);
  /** A catalogue entry the form should start from. */
  const [preset, setPreset] = useState<Provider | null>(null);
  const [saved, setSaved] = useState(false);
  const [search, setSearch] = useState('');
  const [filter, setFilter] = useState<SourceFilter>('all');
  const [sourcesOpen, setSourcesOpen] = useState<boolean | null>(loadSourcesOpen);
  const [adding, setAdding] = useState(false);
  const [login, setLogin] = useState<Provider | null>(null);
  /** The custom-endpoint drawer: three fields, its own component. */
  const [customOpen, setCustomOpen] = useState(false);
  const visibleSources = filterSources(query.data ?? [], search, filter);
  const catalogue = providers.data?.providers ?? [];

  // Which platform each existing source came from. A source created before the
  // field existed has no id and counts nowhere, which is a real answer now that
  // the form records the link whenever a platform was chosen.
  const linkedByProvider = useMemo(() => {
    const counts = new Map<string, number>();
    for (const source of query.data ?? []) {
      if (!source.provider_id) continue;
      counts.set(source.provider_id, (counts.get(source.provider_id) ?? 0) + 1);
    }
    return counts;
  }, [query.data]);

  // Group per provider id, for the card badges.
  const groupByProvider = useMemo(() => {
    const map = new Map<string, ProviderGroup>();
    for (const provider of catalogue) map.set(provider.id, groupOf(provider));
    return map;
  }, [catalogue]);
  const counts = providerCounts(catalogue, new Set(linkedByProvider.keys()));
  const sourcesExpanded = sourcesOpen ?? ((query.data?.length ?? 0) <= SOURCES_FOLD_THRESHOLD);

  function toggleSources() {
    const next = !sourcesExpanded;
    setSourcesOpen(next);
    saveSourcesOpen(next);
  }
  function pick(provider: Provider) {
    setAdding(false);
    setSaved(false);
    // A platform whose credential comes from a login cannot be created from a
    // form: the login has to run first and produce the credential. Sending the
    // operator to the form would give them a password box for a secret they
    // cannot type.
    //
    // `password` is the same argument with a different shape: the platform issues the
    // credential in exchange for an account password, and only the login flow knows
    // how to encrypt it. Reaching the source form instead would ask for a "secret"
    // that is not the session the gateway actually needs.
    if (provider.login === 'device' || provider.login === 'oauth' || provider.login === 'password') {
      setLogin(provider);
      return;
    }
    setPreset(provider);
    setEditing('new');
  }
  function custom() {
    setAdding(false);
    setSaved(false);
    setCustomOpen(true);
  }

  return <div className="page stack">
    <PageHeading title={t('sources')} description={t('sourcesDesc')}>
      <RefreshButton refresh={() => { void query.refetch(); void providers.refetch(); void groups.refetch(); }} busy={query.isFetching || providers.isFetching} />
      <button className="button button-primary" onClick={() => setAdding(true)} data-testid="source-add"><Plus size={16} />{t('addSource')}</button>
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

    {Boolean(query.data?.length) && <section className="panel">
      <div className="filter-bar">
        <label className="search-field"><Search size={16} /><input aria-label={t('searchSources')} placeholder={t('searchSources')} value={search} onChange={event => setSearch(event.target.value)} /></label>
        <select aria-label={t('status')} value={filter} onChange={event => setFilter(event.target.value as SourceFilter)}><option value="all">{t('allSources')}</option><option value="enabled">{t('enabledSources')}</option><option value="disabled">{t('disabledSources')}</option><option value="demo">{t('demoSources')}</option><option value="attention">{t('attentionSources')}</option></select>
      </div>
      <p className="hint" role="status">{t('sourceResults', { shown: visibleSources.length, total: query.data?.length ?? 0 })}</p>
    </section>}

    {query.isPending || providers.isPending ? <Loading /> : <>
      {/* Same shell as the grant and route panels: a `panel` wrapping the heading,
          so all three read as siblings. As a bare `section.stack` this one had no
          border, no padding and no icon, which is why it looked like a different
          kind of thing from the two below it. */}
      {Boolean(query.data?.length) && <section className="panel" data-testid="configured-sources">
        <div className="section-heading">
          <button type="button" className="category-toggle" aria-expanded={sourcesExpanded} onClick={toggleSources} data-testid="configured-toggle">
            <span className={sourcesExpanded ? 'category-chevron open' : 'category-chevron'} aria-hidden="true">▸</span>
            <h2><Network size={18} />{t('configuredSources')}</h2>
            <Badge tone="neutral">{query.data?.length ?? 0}</Badge>
          </button>
          {!sourcesExpanded && <span className="hint">{t('configuredFoldedHint')}</span>}
        </div>
        <Collapse open={sourcesExpanded} testId="configured-body">
          {!visibleSources.length
            ? <EmptyState title={t('noSourceMatches')}><button className="button" onClick={() => { setSearch(''); setFilter('all'); }}>{t('clearFilter')}</button></EmptyState>
            : <div className="source-grid" data-columns={narrow ? 1 : undefined}>{visibleSources.map(source => <SourceCard
              key={source.id}
              source={source}
              providerGroup={source.provider_id ? groupByProvider.get(source.provider_id) : undefined}
              onEdit={() => { setSaved(false); setPreset(null); setEditing(source); }}
            />)}</div>}
        </Collapse>
      </section>}

      {!query.data?.length && !providers.error && <section className="panel">
        <EmptyState title={t('noSources')} description={t('noSourcesDesc')}>
          <button className="button button-primary" onClick={() => setAdding(true)}><Plus size={16} />{t('addSource')}</button>
        </EmptyState>
      </section>}
    </>}

    {adding && <AddSourceDrawer
      providers={catalogue}
      linked={linkedByProvider}
      onPick={pick}
      onCustom={custom}
      onClose={() => setAdding(false)}
    />}
    {editing && <SourceForm
      /* The form keeps its own draft state, and `useState` initialisers only run on
         the first mount. Without a key React reuses the same instance for the next
         platform, so opening 自定义 after OVHcloud showed OVHcloud's name, address
         and models — every window looked like the previous one. Keying by the
         platform (or "new" for a hand-typed endpoint) forces a fresh instance per
         opening. */
      key={editing === 'new' ? `new-${preset?.id ?? 'custom'}` : editing.id}
      source={editing === 'new' ? undefined : editing}
      preset={editing === 'new' && preset ? providerPreset(preset, language) : undefined}
      onClose={() => { setEditing(null); setPreset(null); }}
      onSaved={() => { setEditing(null); setPreset(null); setSaved(true); }}
    />}
    {customOpen && <CustomEndpointDrawer
      onClose={() => setCustomOpen(false)}
      onSaved={() => { setCustomOpen(false); setSaved(true); }}
    />}
    {login && <LoginDrawer provider={login} name={login.name.default}
      onClose={() => setLogin(null)}
      onAuthorized={() => { setLogin(null); setSaved(true); void query.refetch(); }}
      /* The platform refused the driven flow, so open the credential form for the
         same platform. The operator still has to obtain the token themselves; the
         point is that the next step exists instead of a dead end. */
      onUseManual={() => { const provider = login; setLogin(null); setPreset(provider); setEditing('new'); }} />}
    <GrantPanel />
    <RoutePanel />
  </div>;
}
