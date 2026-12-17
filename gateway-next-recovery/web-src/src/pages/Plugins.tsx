import { useEffect, useMemo, useRef, useState } from 'react';
import { useMutation, useQueries, useQuery } from '@tanstack/react-query';
import {
  ChevronDown, KeyRound, MonitorCog, RefreshCw, Search, SlidersHorizontal, SquareArrowOutUpRight, Store, Trash2, Undo2,
} from 'lucide-react';
import { api, ApiError } from '../lib/api';
import { installAndEnable } from '../lib/packageInstall';
import type {
  InstalledPackage, MarketEntry, PackageActivity, PackageUpdate, PackageUpdates, Provider,
  ProviderConnection, SubscriptionAccount,
} from '../lib/types';
import {
  packageLoginEntries, runtimeLoginEntries, type RuntimeProvider, type RuntimePrompt,
} from '../lib/providers';
import { queryClient, useProviderConnections, useProviders, useSubscriptions } from '../lib/queries';
import { usePreferences } from '../components/Preferences';
import { useConfirm } from '../components/Confirm';
import { Badge, EmptyState, ErrorNotice, Loading } from '../components/UI';
import { Drawer } from '../components/Drawer';
import { ExpandableText } from '../components/ExpandableText';
import { LoginDrawer } from './providers/LoginDrawer';
import { PackageLoginDrawer } from './providers/PackageLoginDrawer';
import { PackageKeyForm } from './providers/PackageKeyForm';
import { PluginPage, type PluginPageAction } from './plugins/PluginPage';
import { PluginPanels } from './plugins/PluginPanel';
import { AgentConfigDrawer } from './plugins/AgentConfigDrawer';
import { PackageOptionsDrawer } from './plugins/PackageOptionsDrawer';
import { DiscoverPanel, PluginLogo, kindLabel } from './plugins/DiscoverPanel';
import { formatDate, sanitize } from '../lib/format';
import type { Translator } from '../i18n';

interface PluginGroup {
  name: string;
  versions: InstalledPackage[];
  active: InstalledPackage;
  entry?: MarketEntry;
  connections: ProviderConnection[];
  update?: PackageUpdate;
}

/**
 * Plugins workspace, modelled on magpie's page: Installed keeps one row per
 * package with its update state and actions; Discover is the full market with
 * the week's picks, shelves by kind and one-click install/update. Entering the
 * page refreshes an out-of-date catalogue and asks npm for updates, instead of
 * showing yesterday's cache until someone presses a button.
 */
/**
 * One line for a package's runtime counters. Notifications are counted but not
 * timed, so they are listed without an average; a zero counter is left out
 * instead of printing "0 hooks".
 */
function activityLine(activity: PackageActivity, t: Translator): string {
  const parts: string[] = [];
  if (activity.requests > 0) {
    parts.push(t('packageHookCalls', { count: activity.requests, failed: activity.request_failures, avg: activity.average_ms }));
  }
  if (activity.strategies > 0) {
    parts.push(t('packageDecisions', { count: activity.strategies, failed: activity.strategy_failures, avg: activity.average_ms }));
  }
  if (activity.middleware > 0) {
    parts.push(t('packageMiddleware', { count: activity.middleware, failed: activity.middleware_failures, avg: activity.average_ms }));
  }
  if (activity.middleware_events > 0) {
    parts.push(t('packageEvents', { count: activity.middleware_events, failed: activity.middleware_event_failures }));
  }
  if (activity.responses > 0) parts.push(t('packageNotifications', { count: activity.responses }));
  if (activity.signins > 0) parts.push(t('packageSignIns', { count: activity.signins }));
  return parts.join(' · ');
}

export function PluginsPage() {
  const { t, language } = usePreferences();
  const { ask, dialog } = useConfirm();
  const packages = useQuery({ queryKey: ['market-packages'], queryFn: () => api.marketPackages(), retry: false });
  // The reference's Plugins page says which row menus a plugin adds to; the
  // actions endpoint is the only place that knows.
  const pageActions = useQuery({ queryKey: ['plugin-actions'], queryFn: () => api.pluginActions(), retry: false, staleTime: 60_000 });
  const market = useQuery({ queryKey: ['plugin-market'], queryFn: () => api.market(), retry: false });
  const catalogue = useProviders();
  const connections = useProviderConnections();
  const subscriptions = useSubscriptions();
  const [tab, setTab] = useState<'installed' | 'discover' | 'agents'>('installed');
  const [search, setSearch] = useState('');
  const [kindFilter, setKindFilter] = useState('');
  const [detailId, setDetailId] = useState<string | null>(null);
  // A community page package, opened in its sandboxed frame.
  const [pageFor, setPageFor] = useState<{ id: string; title: string } | null>(null);
  const [agentFor, setAgentFor] = useState<{ id: string; title: string } | null>(null);
  // A row item a page adds to an agent's menu (the reference's `agents`+`agent`).
  const [agentMenu, setAgentMenu] = useState<{ x: number; y: number; id: string; name: string } | null>(null);
  const [agentPage, setAgentPage] = useState<{ packageId: string; title: string; action: PluginPageAction } | null>(null);
  const [optionsFor, setOptionsFor] = useState<{ id: string; title: string } | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  // Versions this page installed a moment ago. The update list only refreshes
  // after a network round trip over every installed package, so without this a
  // second click would ask to install the version that is already active and
  // the backend would answer 409 PACKAGE_ALREADY_INSTALLED.
  const [handledUpdates, setHandledUpdates] = useState<Record<string, string>>({});
  const [loginFor, setLoginFor] = useState<{ provider: Provider; method?: string } | null>(null);
  const [openLogin, setOpenLogin] = useState<string | null>(null);
  const [inlineKey, setInlineKey] = useState<{
    packageId: string; providerId: string; methodIndex: number; label: string; prompts: RuntimePrompt[];
  } | null>(null);
  const [packageLoginFor, setPackageLoginFor] = useState<{
    packageId: string;
    providerId: string;
    providerName: string;
    methodIndex: number;
    methodType: 'api' | 'oauth';
    methodLabel: string;
    prompts: RuntimePrompt[];
  } | null>(null);

  const installed = packages.data?.packages ?? [];
  const accounts = useMemo(() => {
    const map = new Map<string, SubscriptionAccount>();
    for (const account of subscriptions.data ?? []) map.set(account.id, account);
    return map;
  }, [subscriptions.data]);
  const agentPackages = installed.filter(pkg => !!pkg.manifest.agent);
  const agentActions = (pageActions.data?.actions ?? []).filter(action => action.menu === 'agent');
  useEffect(() => {
    if (!agentMenu) return;
    const close = () => setAgentMenu(null);
    window.addEventListener('click', close);
    window.addEventListener('scroll', close, true);
    return () => {
      window.removeEventListener('click', close);
      window.removeEventListener('scroll', close, true);
    };
  }, [agentMenu]);
  const entries = market.data?.entries ?? [];
  // The Discover count includes the tagged catalogue, so the tab has to read the
  // same query the panel does. Reading only `entries` showed "Discover 158"
  // above a page listing 809, which reads as a contradiction.
  const tagged = useQuery({
    queryKey: ['market-tagged'],
    queryFn: () => api.marketTagged(),
    retry: false,
    staleTime: 30 * 60_000,
  });
  // The Discover count is the union of both catalogues, not their sum: 35
  // packages appear in the curated registry and the tagged list, and adding them
  // twice made the tab read "Discover 844" above a page that says 809.
  const discoverCount = useMemo(() => {
    const listed = new Set(entries.map(entry => entry.package));
    const extra = (tagged.data?.plugins ?? []).filter(plugin => !listed.has(plugin.package)).length;
    return entries.length + extra;
  }, [entries, tagged.data]);
  const updates = useQuery<PackageUpdates>({
    queryKey: ['package-updates'],
    queryFn: () => api.packageUpdates(),
    retry: false,
    enabled: installed.length > 0,
    staleTime: 5 * 60_000,
  });
  const stats = useQuery({
    queryKey: ['market-stats'],
    queryFn: () => api.marketStats(),
    retry: false,
    enabled: entries.length > 0,
    staleTime: 30 * 60_000,
  });
  const mirror = useQuery({
    queryKey: ['market-mirror'],
    queryFn: () => api.marketMirror(),
    retry: false,
  });
  const mirrorToggle = useMutation({
    mutationFn: (on: boolean) => api.setMarketMirror(on),
    onSuccess: data => {
      setNotice(t(data.on ? 'marketMirrorOn' : 'marketMirrorOff'));
      void queryClient.invalidateQueries({ queryKey: ['plugin-market'] });
      void queryClient.invalidateQueries({ queryKey: ['market-stats'] });
      void queryClient.invalidateQueries({ queryKey: ['market-mirror'] });
    },
  });
  const refreshMarket = useMutation({
    mutationFn: () => api.refreshMarket(),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['plugin-market'] });
      void queryClient.invalidateQueries({ queryKey: ['market-stats'] });
    },
  });
  const refreshedOnce = useRef(false);
  useEffect(() => {
    if (refreshedOnce.current) return;
    const data = market.data;
    if (!data?.configured) return;
    // Only ask when the copy on screen is old or missing. Asking on every open
    // made each visit wait out a slow host for a catalogue that was already
    // good, and turned a slow network into a visible failure.
    if (!data.stale && !data.never_fetched && data.entries.length > 0) return;
    refreshedOnce.current = true;
    refreshMarket.mutate();
  }, [market.data, refreshMarket]);

  const groups = useMemo<PluginGroup[]>(() => {
    const names = [...new Set(installed.map(entry => entry.package))];
    return names.map(name => {
      const versions = installed.filter(entry => entry.package === name);
      const active = versions.find(version => version.active)
        ?? versions.find(version => version.status === 'enabled')
        ?? versions[0];
      return {
        name,
        versions,
        active,
        entry: entries.find(entry => entry.package === name),
        connections: (connections.data ?? []).filter(conn => conn.package_name === name),
        update: updates.data?.packages.find(update => update.package === name),
      };
    }).sort((a, b) => (a.entry?.name ?? a.name).localeCompare(b.entry?.name ?? b.name, language === 'zh' ? 'zh-CN' : 'en'));
  }, [installed, entries, connections.data, updates.data, language]);

  // Login methods are the only thing the list needs from a package's detail,
  // and that endpoint enumerates the package's factory. Fetch it only for the
  // card the operator actually expanded: the installed list must open with
  // zero per-package requests and zero factory enumerations.
  const details = useQueries({
    queries: groups.map(group => ({
      queryKey: ['market-package-detail', group.active.id],
      queryFn: () => api.marketPackageDetail(group.active.id),
      enabled: openLogin === group.active.id,
      retry: false,
      staleTime: 60_000,
    })),
  });

  // Installing, enabling, removing or rolling back a page changes what the
  // console's own pages carry (panels, row items, a replaced page).
  const refreshPageContributions = () => {
    void queryClient.invalidateQueries({ queryKey: ['plugin-panels'] });
    void queryClient.invalidateQueries({ queryKey: ['plugin-actions'] });
  };
  const act = useMutation({
    mutationFn: ({ id, action }: { id: string; action: 'enable' | 'disable' }) =>
      action === 'enable' ? api.enableMarketPackage(id) : api.disableMarketPackage(id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['market-packages'] });
      refreshPageContributions();
    },
  });
  const remove = useMutation({
    // The card is one plugin, not one version. Deleting only the active row used
    // to leave every older version (and the card) behind, even though the
    // confirmation says the plugin is removed. Refuse first if any connection is
    // pinned to one of these versions; otherwise remove them all.
    mutationFn: async (group: PluginGroup) => {
      const pinned = group.connections.some(connection =>
        group.versions.some(version => version.version === connection.package_version));
      if (pinned) throw new ApiError(409, 'PACKAGE_IN_USE');
      for (const version of group.versions) {
        await api.removeMarketPackage(version.id);
      }
      return group.versions.length;
    },
    onSuccess: () => {
      setDetailId(null);
      void queryClient.invalidateQueries({ queryKey: ['market-packages'] });
      refreshPageContributions();
    },
  });
  const update = useMutation({
    mutationFn: async (list: PluginGroup[]) => {
      let done = 0;
      const settled: { name: string; version: string }[] = [];
      for (const group of list) {
        const version = group.update?.latest_version;
        if (!version) continue;
        await installAndEnable(group.name, version, { allowUnlisted: true });
        done += 1;
        settled.push({ name: group.name, version });
      }
      return { done, settled };
    },
    onSuccess: ({ done, settled }) => {
      setNotice(t('pluginsInstalledUpdatedDone', { n: done }));
      setHandledUpdates(current => {
        const next = { ...current };
        for (const item of settled) next[item.name] = item.version;
        return next;
      });
      void queryClient.invalidateQueries({ queryKey: ['market-packages'] });
      refreshPageContributions();
      void updates.refetch();
    },
  });
  const rollback = useMutation({
    mutationFn: ({ id, version }: { id: string; version: string }) => api.rollbackMarketPackage(id, version),
    onSuccess: () => {
      setNotice(t('marketEnableDone', { version: rollback.variables?.version ?? '' }));
      void queryClient.invalidateQueries({ queryKey: ['market-packages'] });
      refreshPageContributions();
    },
  });

  // A page is declared by the package itself, not implied by its kind:
  // `magpie-workbuddy-plus` is a provider that also ships a page.
  // Older installs predate `manifest.page`; their kind still says page, and the
  // open handler reads the package's own package.json either way.
  const declaresPage = (group: PluginGroup) => !!group.active.manifest.page || kindOfGroup(group) === 'page';
  const kindOfGroup = (group: PluginGroup) => group.entry?.category ?? group.active.manifest.kind ?? 'other';
  const filtered = groups.filter(group => {
    if (kindFilter && kindOfGroup(group) !== kindFilter) return false;
    const needle = search.trim().toLocaleLowerCase();
    if (!needle) return true;
    return [group.name, group.entry?.name ?? '', ...group.active.manifest.provider_ids]
      .join(' ').toLocaleLowerCase().includes(needle);
  });
  const outdated = groups.filter(group => {
    const latest = group.update?.latest_version;
    return !!latest && !!group.update?.update_available && handledUpdates[group.name] !== latest;
  });
  const activeCount = groups.filter(group => group.active.status === 'enabled').length;

  const loginEntries = (group: PluginGroup, index: number) => {
    const runtime = details[index]?.data?.providers_runtime as unknown as RuntimeProvider[] | undefined;
    if (runtime?.length) return runtimeLoginEntries(runtime, catalogue.data?.providers ?? []);
    const catalogueEntries = packageLoginEntries(group.active.manifest.provider_ids, group.name, catalogue.data?.providers ?? []);
    if (catalogueEntries.length) {
      return catalogueEntries.map(({ provider, method }) => ({
        provider, runtimeId: provider.id, runtimeName: provider.name.default, method,
        runtimeMethod: undefined, methodIndex: undefined,
      }));
    }
    // Last resort: the package's own statically scanned `auth.methods`. Doubao
    // Work's factory needs a desktop app lookup that enumeration must not run,
    // so its runtime list is empty even though the package declares one method.
    const providerId = group.active.manifest.provider_ids[0] ?? group.name;
    const staticMethods = (details[index]?.data?.auth_methods ?? []) as {
      type: string; label: string; provider_id?: string;
    }[];
    return staticMethods
      .filter(method => method.type === 'oauth' || method.type === 'api')
      .map((method, methodIndex) => ({
        provider: null,
        runtimeId: method.provider_id ?? providerId,
        runtimeName: undefined,
        method: {
          id: `static-${methodIndex}`,
          kind: (method.type === 'oauth' ? 'oauth' : 'manual') as Provider['login'],
          label: { default: method.label },
          available: true,
        },
        runtimeMethod: { type: method.type as 'api' | 'oauth', label: method.label },
        methodIndex,
      }));
  };

  const totalModels = connections.data?.length ?? 0;
  const detailGroup = groups.find(group => group.active.id === detailId)
    ?? groups.find(group => group.versions.some(version => version.id === detailId));

  return <div className="page stack">
    <div className="page-heading">
      <div>
        <h1>{t('plugins')}</h1>
        <p>{t('pluginsDiscoverHint')}</p>
      </div>
      <div className="actions">
        <button type="button" className="button button-small" data-testid="plugins-check-updates"
          onClick={() => { void updates.refetch(); }}
          disabled={updates.isFetching || !installed.length}>
          <RefreshCw size={13} className={updates.isFetching ? 'spin' : undefined} />
          {t(updates.isFetching ? 'working' : 'marketCheckUpdates')}
        </button>
        <button type="button" className="button button-primary" data-testid="plugins-market"
          onClick={() => setTab('discover')}>
          <Store size={14} />{t('pluginsTabDiscover')}
        </button>
      </div>
    </div>

    <div className="plugins-tabs" role="tablist" aria-label={t('plugins')}>
      <button type="button" role="tab" aria-selected={tab === 'installed'}
        className={`button button-small${tab === 'installed' ? ' button-primary' : ''}`}
        data-testid="plugins-tab-installed" onClick={() => setTab('installed')}>
        {t('pluginsTabInstalled')}<em>{groups.length}</em>
      </button>
      <button type="button" role="tab" aria-selected={tab === 'discover'}
        className={`button button-small${tab === 'discover' ? ' button-primary' : ''}`}
        data-testid="plugins-tab-discover" onClick={() => setTab('discover')}>
        {t('pluginsTabDiscover')}{discoverCount > 0 && <em>{discoverCount}</em>}
      </button>
      <button type="button" role="tab" aria-selected={tab === 'agents'}
        className={`button button-small${tab === 'agents' ? ' button-primary' : ''}`}
        data-testid="plugins-tab-agents" onClick={() => setTab('agents')}>
        {t('agentsTab')}<em>{agentPackages.length}</em>
      </button>
      {mirror.data && <button type="button" role="switch" aria-checked={mirror.data.on}
        className={`mirror-switch${mirror.data.on ? ' on' : ''}`} title={t('marketMirrorHint')}
        data-testid="market-mirror-toggle" disabled={mirrorToggle.isPending}
        onClick={() => mirrorToggle.mutate(!mirror.data!.on)}>
        <span>{t('marketMirror')}</span>
        <span className="mirror-track" aria-hidden="true"><i /></span>
      </button>}
    </div>

    {tab === 'installed' && <div className="stats-grid">
      <div className="stat-card"><span className="stat-label">{t('marketInstalled')}</span><strong>{groups.length}</strong></div>
      <div className="stat-card"><span className="stat-label">{t('marketStatusEnabled')}</span><strong>{activeCount}</strong></div>
      <div className="stat-card"><span className="stat-label">{t('providers')}</span><strong>{totalModels}</strong></div>
      <div className="stat-card"><span className="stat-label">{t('marketCheckUpdates')}</span><strong>{outdated.length}</strong></div>
    </div>}

    {notice && <p className="notice" role="status" data-testid="plugins-notice">{notice}</p>}
    {packages.error && <ErrorNotice error={packages.error} retry={() => { void packages.refetch(); }} />}
    {act.error && <ErrorNotice error={act.error} />}
    {remove.error && <ErrorNotice error={remove.error} />}
    {update.error && <ErrorNotice error={update.error} />}
    {rollback.error && <ErrorNotice error={rollback.error} />}
    {/* A failed catalogue refresh belongs to Discover, not to the installed list:
        local packages stay usable when the remote directory is offline. With a
        usable cached copy the list keeps working and only a quiet line says so. */}
    {tab === 'discover' && refreshMarket.error && !entries.length && <ErrorNotice error={refreshMarket.error} />}
    {tab === 'discover' && refreshMarket.error && entries.length > 0 && <p className="hint" data-testid="market-refresh-quiet">
      {t('marketRefreshFailedCached')}
    </p>}

    {tab === 'installed' ? <div className="stack">
      <div className="discover-bar">
        <label className="search-field discover-search">
          <Search size={16} />
          <input aria-label={t('pluginsInstalledSearch')} placeholder={t('pluginsInstalledSearch')}
            value={search} onChange={event => setSearch(event.target.value)} data-testid="installed-search" />
        </label>
        <div className="discover-kinds" role="group" aria-label={t('marketCategory')}>
          <button type="button" className={`button button-small${kindFilter === '' ? ' button-primary' : ''}`}
            onClick={() => setKindFilter('')}>{t('pluginsDiscoverAllKinds')}</button>
          {[...new Set(groups.map(kindOfGroup))].map(value =>
            <button type="button" key={value}
              className={`button button-small${kindFilter === value ? ' button-primary' : ''}`}
              onClick={() => setKindFilter(value)}>{t(kindLabel(value))}</button>)}
        </div>
      </div>

      {outdated.length > 0 && <div className="plugins-updates" data-testid="plugins-updates">
        <span className="plugins-update-dot" aria-hidden="true" />
        <span className="grow">{t('pluginsInstalledUpdated', { n: outdated.length })}</span>
        <button type="button" className="button button-small button-primary" data-testid="plugins-update-all"
          disabled={update.isPending} onClick={() => update.mutate(outdated)}>
          <RefreshCw size={12} className={update.isPending ? 'spin' : undefined} />
          {t(update.isPending ? 'pluginsInstalledUpdating' : 'pluginsInstalledUpdateAll')}
        </button>
      </div>}

      {packages.isPending ? <Loading /> : !groups.length
        ? <EmptyState title={t('marketInstalled')} description={t('marketInstalledEmpty')} />
        : !filtered.length
          ? <p className="hint" data-testid="installed-empty-filter">{t('pluginsInstalledNoMatch')}</p>
          : <div className="entity-grid">{filtered.map(group => {
            const index = groups.indexOf(group);
            const logins = loginEntries(group, index);
            const signedIn = group.connections.some(conn =>
              !!conn.credential_ref || (conn.auth_kind !== 'none' && conn.status === 'ready'));
            const configured = group.connections.length > 0;
            // A tools/page/middleware package has no account to sign in to. It
            // still gets the disclosure if it declares a provider or already has
            // a connection; otherwise "Sign in" would open an empty panel.
            const providerish = kindOfGroup(group) === 'provider'
              || (group.active.manifest.provider_ids?.length ?? 0) > 0;
            const canSignIn = providerish || configured || signedIn;
            const busy = update.isPending && update.variables?.some(item => item.name === group.name);
            const updateAvailable = group.update?.update_available && group.update.latest_version
              && handledUpdates[group.name] !== group.update.latest_version;
            const accountRef = group.connections.find(conn => conn.credential_ref)?.credential_ref;
            const account = accountRef ? accounts.get(accountRef) : undefined;
            const accountWho = account
              ? account.name.replace(/^magpie · [^·]+ · /, '').replace(/^magpie · [^·]+$/, '').trim()
              : '';
            const summary = sanitize(group.entry?.summary?.[language === 'zh' ? 'zh' : 'en']
              ?? group.entry?.summary?.en ?? group.active.manifest.description ?? '');
            const loginOpen = openLogin === group.active.id;
            return <article className="panel entity-card" key={group.name}
              data-testid={`plugin-${group.active.id}`}>
              <div className="entity-icon">
                <PluginLogo entry={group.entry ?? { package: group.name, name: group.name, category: 'provider', providers: [], known_provider_ids: [], summary: null, icon: null, community: false, replaces: null, supported: true, runnable: false, blocked_reason: '' }} size={40} />
              </div>
              <div className="entity-content">
                <div className="entity-head">
                  <div className="entity-title">
                    <button type="button" className="entity-name" data-testid={`plugin-open-${group.active.id}`}
                      onClick={() => setDetailId(group.active.id)}>
                      {sanitize(group.entry?.name ?? group.name)}
                    </button>
                    {group.active.status !== 'enabled' && <Badge tone="neutral">
                      {t(group.active.status === 'disabled' ? 'marketStatusDisabled' : 'marketStatusInstalled')}
                    </Badge>}
                    {!!updateAvailable && <Badge tone="warning">{t('marketUpdateAvailable', { version: group.update?.latest_version ?? '' })}</Badge>}
                    {group.active.manifest.unreviewed && <span title={t('pluginUnreviewedHint')}><Badge tone="bad">{t('pluginUnreviewed')}</Badge></span>}
                    <Badge tone="neutral">{t(kindLabel(kindOfGroup(group)))}</Badge>
                    {signedIn && <Badge tone="good">{t('pluginsInstalledConnected')}</Badge>}
                    {!signedIn && configured && <Badge tone="warning">{t('pluginsInstalledUnconfigured')}</Badge>}
                  </div>
                  <div className="entity-controls">
                    <label className="entity-switch" title={t('sourceEnabled')}>
                      <input type="checkbox" checked={group.active.status === 'enabled'}
                        disabled={act.isPending} data-testid={`plugin-toggle-${group.active.id}`}
                        aria-label={`${t('sourceEnabled')} ${group.name}`}
                        onChange={() => act.mutate({
                          id: group.active.id,
                          action: group.active.status === 'enabled' ? 'disable' : 'enable',
                        })} />
                    </label>
                    <button type="button" className="icon-button button-danger"
                      aria-label={`${t('delete')} ${group.name}`} data-testid={`plugin-delete-${group.active.id}`}
                      disabled={remove.isPending}
                      onClick={() => {
                        void ask(t('pluginDeleteConfirm', { name: group.name })).then(ok => { if (ok) remove.mutate(group); });
                      }}>
                      <Trash2 size={15} />
                    </button>
                  </div>
                </div>
                {summary
                  ? <ExpandableText text={summary} testId={`plugin-summary-${group.active.id}`} />
                  : null}
                <div className="entity-foot">
                  {canSignIn ? <button type="button" className="entity-disclosure" aria-expanded={loginOpen}
                    data-testid={`plugin-login-toggle-${group.active.id}`}
                    disabled={group.active.status !== 'enabled'}
                    onClick={() => setOpenLogin(loginOpen ? null : group.active.id)}>
                    <KeyRound size={14} />
                    <span>{signedIn
                      ? `${t('entitySignedIn')}${accountWho ? ` · ${accountWho}` : ''}${account ? ` · ${account.status === 'active' ? t('providerAccountActive') : account.status === 'expired' ? t('providerAccountExpired') : account.status === 'unknown' ? t('providerAccountUnknown') : account.status}` : ''}`
                      : t('pluginSignIn')}</span>
                    {logins.length > 0 && <span className="hint">· {t(logins.length === 1 ? 'entityMethodsOne' : 'entityMethods', { count: logins.length })}</span>}
                    <ChevronDown size={14} className={loginOpen ? 'entity-chevron open' : 'entity-chevron'} />
                  </button> : <span className="entity-disclosure entity-disclosure-static">
                    <KeyRound size={14} />
                    <span>{t('pluginNoSignIn')}</span>
                  </span>}
                  <div className="entity-extra">
                    {group.active.status === 'enabled' && declaresPage(group) &&
                      <button type="button" className="icon-button" title={t('pluginOpenPage')}
                        aria-label={t('pluginOpenPage')} data-testid={`plugin-page-${group.active.id}`}
                        onClick={() => setPageFor({ id: group.active.id, title: group.entry?.name ?? group.name })}>
                        <SquareArrowOutUpRight size={15} />
                      </button>}
                    {group.active.status === 'enabled' && !!group.active.manifest.agent &&
                      <button type="button" className="icon-button" title={t('pluginConfigureAgent')}
                        aria-label={t('pluginConfigureAgent')} data-testid={`plugin-agent-${group.active.id}`}
                        onClick={() => setAgentFor({ id: group.active.id, title: group.entry?.name ?? group.name })}>
                        <MonitorCog size={15} />
                      </button>}
                    {group.active.status === 'enabled' && !!group.active.manifest.has_options &&
                      <button type="button" className="icon-button" title={t('pluginOptions')}
                        aria-label={t('pluginOptions')} data-testid={`plugin-options-${group.active.id}`}
                        onClick={() => setOptionsFor({ id: group.active.id, title: group.entry?.name ?? group.name })}>
                        <SlidersHorizontal size={15} />
                      </button>}
                    {!!updateAvailable && <button type="button" className="button button-small button-primary"
                      data-testid={`plugin-update-${group.active.id}`} disabled={update.isPending}
                      onClick={() => update.mutate([group])}>
                      <RefreshCw size={12} className={busy ? 'spin' : undefined} />
                      {t(busy ? 'pluginsInstalledUpdating' : 'pluginsDiscoverUpdate', { v: group.update?.latest_version ?? '' })}
                    </button>}
                  </div>
                </div>
                {loginOpen && <div className="entity-login-body">
                  {details[index]?.isPending ? <Loading /> : logins.length > 0
                    ? <div className="login-methods">
                      {logins.map((login, mi) => {
                        const { provider, runtimeId, runtimeName, method, runtimeMethod, methodIndex } = login;
                        const canCatalogue = !!provider && method.available;
                        const canPackage = !!runtimeMethod && methodIndex !== undefined;
                        const label = runtimeMethod?.label
                          || (method.label as { translations?: Record<string, string>; default?: string } | null)?.translations?.['zh-CN']
                          || (method.label as { default?: string } | null)?.default
                          || t('loginMethodDevice');
                        return <button key={`${runtimeId}-${method.id}-${mi}`} type="button"
                          className="button login-method-choice"
                          data-testid={`plugin-signin-${group.active.id}-${mi}`}
                          disabled={!canCatalogue && !canPackage}
                          onClick={() => {
                            if (runtimeMethod?.type === 'api' && canPackage) {
                              setInlineKey({
                                packageId: group.active.id,
                                providerId: runtimeId,
                                methodIndex: methodIndex!,
                                label,
                                prompts: (runtimeMethod as { prompts?: RuntimePrompt[] } | undefined)?.prompts ?? [],
                              });
                            } else if (canCatalogue) {
                              setLoginFor({ provider: provider!, method: method.id });
                            } else if (canPackage) {
                              setPackageLoginFor({
                                packageId: group.active.id,
                                providerId: runtimeId,
                                providerName: runtimeName ?? runtimeId,
                                methodIndex: methodIndex!,
                                methodType: runtimeMethod!.type,
                                methodLabel: runtimeMethod!.label || method.label?.default || t('loginMethodDevice'),
                                prompts: (runtimeMethod as { prompts?: RuntimePrompt[] } | undefined)?.prompts ?? [],
                              });
                            }
                          }}>
                          <KeyRound size={13} />
                          <span>{label}</span>
                          <span className="hint">{t(runtimeMethod?.type === 'api' ? 'loginMethodManual' : 'loginMethodOauth')}</span>
                        </button>;
                      })}
                    </div>
                    : <p className="hint">{t('pluginNoLoginMethod')}</p>}
                  {inlineKey && inlineKey.packageId === group.active.id && <PackageKeyForm
                    packageId={inlineKey.packageId}
                    providerId={inlineKey.providerId}
                    methodIndex={inlineKey.methodIndex}
                    label={inlineKey.label}
                    prompts={inlineKey.prompts}
                    onCancel={() => setInlineKey(null)}
                    onSaved={() => {
                      setInlineKey(null);
                      void queryClient.invalidateQueries({ queryKey: ['market-packages'] });
                      void queryClient.invalidateQueries({ queryKey: ['subscriptions'] });
                      void queryClient.invalidateQueries({ queryKey: ['connection-models'] });
                      refreshPageContributions();
                    }} />}
                </div>}
                {(() => {
                  const menus = (pageActions.data?.actions ?? []).filter(action => action.package === group.active.package);
                  if (!menus.length) return null;
                  return <p className="hint" data-testid={`plugin-menus-${group.active.id}`}>
                    {t('pluginAddsMenus', {
                      items: menus.map(action => `${action.titles[language === 'zh' ? 'zh' : 'en'] ?? action.title ?? action.id} (${action.menu})`).join('、'),
                    })}
                  </p>;
                })()}
              </div>
            </article>;
          })}</div>}
    </div> : tab === 'discover' ? <DiscoverPanel
      market={market.data}
      marketError={market.error}
      stats={stats.data}
      packages={installed}
      connections={connections.data ?? []}
      updates={updates.data}
      refreshing={refreshMarket.isPending}
      onRefresh={() => refreshMarket.mutate()}
      onChanged={() => {
        void queryClient.invalidateQueries({ queryKey: ['market-packages'] });
        void updates.refetch();
      }}
      onManage={packageName => {
        setTab('installed');
        setKindFilter('');
        setSearch(packageName);
      }}
    /> : null}

    {/* The reference puts the `settings` slot in a Plugins tab of Settings.
        This console's plugin settings page is this one, so the panels sit under
        the installed list — and only when a plugin has one. */}
    {tab === 'installed' && <PluginPanels slot="settings" />}

    {/* The reference's Agents page: the agent packages this gateway runs and
        the row items a page adds to them. It sits here as a tab because the
        console's six navigation entries are a pinned contract. */}
    {tab === 'agents' && <div className="stack" data-testid="plugins-agents">
      <p className="hint">{t('agentsTabHint')}</p>
      {packages.isPending ? <Loading /> : !agentPackages.length
        ? <EmptyState title={t('agentsEmpty')} description={t('agentsEmptyDesc')} />
        : agentPackages.map(pkg => {
          const title = entries.find(entry => entry.package === pkg.package)?.name ?? pkg.package;
          return <article className="panel plugin-row installed-rich" key={pkg.id}
            data-testid={`agent-row-${pkg.id}`}
            onContextMenu={event => {
              if (!agentActions.length) return;
              event.preventDefault();
              setAgentMenu({ x: event.clientX, y: event.clientY, id: pkg.id, name: title });
            }}>
            <div className="installed-copy">
              <span className="plugin-row-title">
                <strong>{sanitize(title)}</strong>
                <Badge tone={pkg.status === 'enabled' ? 'good' : 'neutral'}>
                  {t(pkg.status === 'enabled' ? 'marketStatusEnabled' : pkg.status === 'disabled' ? 'marketStatusDisabled' : 'marketStatusInstalled')}
                </Badge>
                {pkg.manifest.unreviewed && <Badge tone="bad">{t('pluginUnreviewed')}</Badge>}
              </span>
              <span className="hint">{sanitize(pkg.package)} · v{sanitize(pkg.version)}</span>
              <span className="installed-summary">{sanitize(pkg.manifest.description ?? '')}</span>
            </div>
            <div className="plugin-row-actions">
              <button type="button" className="button button-small" data-testid={`agent-configure-${pkg.id}`}
                onClick={() => setAgentFor({ id: pkg.id, title })}>
                <MonitorCog size={13} />{t('pluginConfigureAgent')}
              </button>
            </div>
          </article>;
        })}
      <PluginPanels slot="agents" />
    </div>}

    {detailGroup && <PluginDetail id={detailGroup.active.id} versions={detailGroup.versions}
      onRollback={version => rollback.mutate({ id: detailGroup.active.id, version })}
      onClose={() => setDetailId(null)} language={language} />}
    {loginFor && <LoginDrawer provider={loginFor.provider} method={loginFor.method} name={loginFor.provider.name.default}
      onClose={() => setLoginFor(null)}
      onAuthorized={() => { void connections.refetch(); void queryClient.invalidateQueries({ queryKey: ['connection-models'] }); }} />}
    {pageFor && <PluginPage packageId={pageFor.id} title={pageFor.title} onClose={() => setPageFor(null)} />}
    {/* A page's items for an agent row: picking one opens the page and tells it
        which item and which agent. */}
    {agentMenu && <div className="context-menu" role="menu" data-testid="agent-action-menu"
      style={{ left: agentMenu.x, top: agentMenu.y }}>
      {agentActions.map(action => {
        const title = action.titles[language === 'zh' ? 'zh' : 'en'] ?? action.title ?? action.page_title ?? action.package;
        return <button key={`${action.package_id}:${action.id}`} type="button" role="menuitem"
          className="context-menu-item"
          onClick={() => {
            setAgentPage({
              packageId: action.package_id,
              title,
              action: { id: action.id, agent: { id: agentMenu.id, name: agentMenu.name } },
            });
            setAgentMenu(null);
          }}>{sanitize(title)}</button>;
      })}
    </div>}
    {agentPage && <PluginPage packageId={agentPage.packageId} title={agentPage.title}
      action={agentPage.action} onClose={() => setAgentPage(null)} />}
    {agentFor && <AgentConfigDrawer packageId={agentFor.id} name={agentFor.title}
      onClose={() => setAgentFor(null)}
      onApplied={() => { void queryClient.invalidateQueries({ queryKey: ['keys'] }); }} />}
    {optionsFor && <PackageOptionsDrawer packageId={optionsFor.id} name={optionsFor.title}
      onClose={() => setOptionsFor(null)} />}
    {packageLoginFor && <PackageLoginDrawer {...packageLoginFor}
      onClose={() => setPackageLoginFor(null)}
      onAuthorized={() => {
        void connections.refetch();
        void queryClient.invalidateQueries({ queryKey: ['connection-models'] });
        void packages.refetch();
      }} />}
    {dialog}
  </div>;
}

function PluginDetail({
  id, versions, onRollback, onClose, language,
}: {
  id: string;
  versions: InstalledPackage[];
  onRollback: (version: string) => void;
  onClose: () => void;
  language: 'zh' | 'en';
}) {
  const { t } = usePreferences();
  const detail = useQuery({ queryKey: ['market-package-detail', id], queryFn: () => api.marketPackageDetail(id), retry: false });
  return <Drawer title={t('pluginDetailTitle')} onClose={onClose} wide testId="plugin-detail">
    {detail.isPending ? <Loading /> : detail.error ? <ErrorNotice error={detail.error} /> : detail.data && <>
      <dl className="module-facts">
        <div><dt>{t('marketVersionLabel')}</dt><dd><code>{sanitize(detail.data.version)}</code></dd></div>
        {detail.data.manifest.provider_ids.length > 0 && <div><dt>{t('marketProviders')}</dt><dd>{detail.data.manifest.provider_ids.map(sanitize).join(' · ')}</dd></div>}
        <div><dt>{t('marketInstalledMeta', { size: detail.data.size_bytes, files: detail.data.files.length })}</dt><dd>{t('marketInstalledAt', { time: formatDate(detail.data.installed_at, language, t('unknown')) })}</dd></div>
      </dl>
      {detail.data.activity && <p className="installed-activity" data-testid={`package-activity-${detail.data.id}`}
        title={t('pluginActivityHint')}>
        {activityLine(detail.data.activity, t)}
        {detail.data.activity.last_error && <span className="installed-last-error">
          {` · ${t('packageLastError', { code: sanitize(detail.data.activity.last_error) })}`}
        </span>}
      </p>}
      {(detail.data.manifest.kind === 'page' || detail.data.manifest.kind === 'agent') &&
        <p className="hint hint-warn">{t('pluginKindScope')}</p>}
      <h3>{t('pluginsInstalledVersions')}</h3>
      <div className="stack">{versions.map(version => <div className="model-row" key={version.id}>
        <code>v{sanitize(version.version)}</code>
        <Badge tone={version.status === 'enabled' ? 'good' : 'neutral'}>
          {t(version.status === 'enabled' ? 'marketStatusEnabled' : version.status === 'disabled' ? 'marketStatusDisabled' : 'marketStatusInstalled')}
        </Badge>
        {version.active && <Badge tone="accent">{t('marketActiveVersion')}</Badge>}
        {!version.active && <button type="button" className="button button-small"
          data-testid={`plugin-rollback-${version.id}`} onClick={() => onRollback(version.version)}>
          <Undo2 size={12} />{t('marketRollbackTo', { version: version.version })}
        </button>}
      </div>)}</div>
      {(detail.data.auth_methods?.length ?? 0) > 0 && <>
        <h3>{t('pluginLoginMethods')}</h3>
        {detail.data.providers_runtime?.length
          ? <div className="stack">{detail.data.providers_runtime.map(rp => <div key={rp.id}>
              <p className="hint"><strong>{sanitize(rp.name)}</strong> <code>{sanitize(rp.id)}</code></p>
              <ul className="plugin-methods">
                {rp.methods.map((m, i) => <li key={i}>
                  <Badge tone={m.type === 'api' ? 'neutral' : 'accent'}>{m.type}</Badge>
                  <span>{sanitize(m.label)}</span>
                </li>)}
              </ul>
            </div>)}</div>
          : <ul className="plugin-methods">
              {detail.data.auth_methods!.map((m, i) => <li key={i}>
                <Badge tone={m.type === 'api' ? 'neutral' : 'accent'}>{m.type}</Badge>
                <span>{sanitize(m.label)}</span>
              </li>)}
            </ul>}
        {detail.data.needs_node && <p className="hint">{detail.data.methods_source === 'runtime' ? t('pluginNodeRuntime') : t('pluginNodeLogin')}</p>}
      </>}
      <h3>{t('pluginReadme')}</h3>
      {detail.data.readme
        ? <pre className="plugin-readme">{detail.data.readme}</pre>
        : <p className="hint">{t('pluginNoReadme')}</p>}
    </>}
  </Drawer>;
}
