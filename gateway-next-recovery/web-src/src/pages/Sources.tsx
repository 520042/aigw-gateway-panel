import { useMemo, useState } from 'react';
import { Plus, Search } from 'lucide-react';
import { filterSources, type SourceFilter } from '../lib/sourceFilters';
import type { Provider, ProviderGroup, Source } from '../lib/types';
import { useProviderGroups, useProviders, useSources } from '../lib/queries';
import { usePreferences } from '../components/Preferences';
import { Badge, EmptyState, ErrorNotice, Loading, PageHeading, RefreshButton, SuccessNotice } from '../components/UI';
import { SourceCard } from './sources/SourceCard';
import { SourceForm } from './sources/SourceForm';
import { RoutePanel } from './sources/RoutePanel';
import { ProviderCard, ProviderGroupHeader } from './sources/ProviderCard';
import { LoginDrawer } from './sources/LoginDrawer';
import { GrantPanel } from './sources/GrantPanel';
import { GROUP_LABEL, GROUP_OPEN_BY_DEFAULT, PROVIDER_GROUPS, groupOf, providerCounts, providerPreset } from '../lib/providers';
import { sanitize } from '../lib/format';

/**
 * How the folder for one group is remembered.
 *
 * Only groups the operator actually toggled are stored; an untouched group
 * follows its default. Persisting every group would freeze today's defaults into
 * every browser, so changing a default later would have no effect.
 */
const FOLD_KEY = 'gateway.source-groups';

function loadFolds(): Record<string, boolean> {
  try {
    const raw = window.localStorage.getItem(FOLD_KEY);
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== 'object') return {};
    const out: Record<string, boolean> = {};
    for (const [key, value] of Object.entries(parsed as Record<string, unknown>)) {
      if (typeof value === 'boolean') out[key] = value;
    }
    return out;
  } catch {
    return {};
  }
}

function saveFolds(folds: Record<string, boolean>) {
  try {
    window.localStorage.setItem(FOLD_KEY, JSON.stringify(folds));
  } catch {
    // A browser that refuses storage must not break the page: the toggle simply
    // does not survive a reload.
  }
}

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
  const [folds, setFolds] = useState<Record<string, boolean>>(loadFolds);
  const [login, setLogin] = useState<Provider | null>(null);
  const visibleSources = filterSources(query.data ?? [], search, filter);
  const catalogue = providers.data?.providers ?? [];
  const needle = search.trim().toLowerCase();

  // Which platform each existing source came from. Sources created before the
  // catalogue existed have no provider id, so they simply count nowhere.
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
    .map(group => ({ group, items: matchedProviders.filter(provider => groupOf(provider) === group) }))
    .filter(entry => entry.items.length > 0), [matchedProviders]);

  const counts = providerCounts(catalogue, new Set(linkedByProvider.keys()));

  function toggle(group: ProviderGroup) {
    setFolds(previous => {
      const open = previous[group] ?? GROUP_OPEN_BY_DEFAULT[group];
      const next = { ...previous, [group]: !open };
      saveFolds(next);
      return next;
    });
  }
  function groupIsOpen(group: ProviderGroup): boolean {
    // A search hit must be visible, otherwise the box hides its own result.
    if (needle.length > 0) return true;
    return folds[group] ?? GROUP_OPEN_BY_DEFAULT[group];
  }
  function add(provider?: Provider) {
    setSaved(false);
    setPreset(provider ?? null);
    setEditing('new');
  }

  return <div className="page stack"><PageHeading title={t('sources')} description={t('sourcesDesc')}>
    <RefreshButton refresh={() => { void query.refetch(); void providers.refetch(); void groups.refetch(); }} busy={query.isFetching || providers.isFetching} />
    <button className="button button-primary" onClick={() => add()} data-testid="source-add"><Plus size={16} />{t('addSource')}</button>
  </PageHeading>
    {saved && <SuccessNotice>{t('sourceSaved')}</SuccessNotice>}
    {query.error && <ErrorNotice error={query.error} retry={() => { void query.refetch(); }} />}
    {providers.error && <ErrorNotice error={providers.error} retry={() => { void providers.refetch(); }} />}

    {/* The catalogue header: how many platforms exist, how many are in use, and
        how many the gateway can log into by itself. Three different questions an
        operator asks before adding anything. */}
    {catalogue.length > 0 && <section className="stat-grid-anchor" data-testid="provider-summary">
      <div className="provider-kpis">
        <div><strong>{counts.total}</strong><span>{t('providerKpiTotal')}</span></div>
        <div><strong>{counts.linked}</strong><span>{t('providerKpiLinked')}</span></div>
        <div><strong>{counts.driven}</strong><span>{t('providerKpiDriven')}</span></div>
        <div><strong>{query.data?.length ?? 0}</strong><span>{t('providerKpiSources')}</span></div>
      </div>
    </section>}

    {/* The search box also filters the catalogue, so it must be present whenever
        either list has content — gating it on configured sources made the
        catalogue unsearchable on a fresh install. */}
    {(Boolean(query.data?.length) || catalogue.length > 0) && <section className="panel"><div className="filter-bar"><label className="search-field"><Search size={16} /><input aria-label={t('searchSources')} placeholder={t('searchSources')} value={search} onChange={event => setSearch(event.target.value)} /></label><select aria-label={t('status')} value={filter} onChange={event => setFilter(event.target.value as SourceFilter)}><option value="all">{t('allSources')}</option><option value="enabled">{t('enabledSources')}</option><option value="disabled">{t('disabledSources')}</option><option value="demo">{t('demoSources')}</option><option value="attention">{t('attentionSources')}</option></select></div><p className="hint" role="status">{t('sourceResults', { shown: visibleSources.length, total: query.data?.length ?? 0 })}</p></section>}

    {query.isPending || providers.isPending ? <Loading /> : <>
      {/* Configured sources. Only shown when there are some, so an empty install
          leads with the catalogue instead of an empty panel. */}
      {Boolean(query.data?.length) && <section className="stack" data-testid="configured-sources">
        <div className="section-heading"><h2>{t('configuredSources')}</h2><Badge tone="neutral">{query.data?.length ?? 0}</Badge></div>
        {!visibleSources.length
          ? <section className="panel"><EmptyState title={t('noSourceMatches')}><button className="button" onClick={() => { setSearch(''); setFilter('all'); }}>{t('clearFilter')}</button></EmptyState></section>
          : <div className="source-grid">{visibleSources.map(source => <SourceCard key={source.id} source={source} onEdit={() => { setSaved(false); setPreset(null); setEditing(source); }} />)}</div>}
      </section>}

      {/* The platform catalogue, grouped by where the credential comes from. */}
      {catalogue.length > 0 && <section className="stack" data-testid="provider-catalogue">
        <div className="section-heading"><h2>{t('providerCatalogue')}</h2>
          <span className="hint">{t('providerCatalogueHint')}</span></div>
        {!matchedProviders.length && <section className="panel"><EmptyState title={t('noProviderMatches')}><button className="button" onClick={() => setSearch('')}>{t('clearFilter')}</button></EmptyState></section>}
        {grouped.map(({ group, items }) => {
          const open = groupIsOpen(group);
          const recorded = groups.data?.find(entry => entry.group === group)?.count;
          return <section className="category-panel" key={group} data-testid={`provider-group-${group}`}>
            <ProviderGroupHeader group={group} count={recorded ?? items.length} open={open} onToggle={() => toggle(group)} />
            {open && <div className="provider-grid">{items.map(provider =>
              <ProviderCard key={provider.id} provider={provider} linkedSources={linkedByProvider.get(provider.id) ?? 0}
                onLogin={() => setLogin(provider)} onAdd={() => add(provider)} />)}</div>}
          </section>;
        })}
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
    {/* A driven platform opens its own flow. The drawer polls until the platform
        issues a token, then the account exists and the source can be added. */}
    {login && <LoginDrawer provider={login} name={login.name.default}
      onClose={() => setLogin(null)}
      onAuthorized={() => { setLogin(null); setSaved(true); void query.refetch(); }} />}
    <GrantPanel />
    <RoutePanel />
  </div>;
}

export { GROUP_LABEL };
