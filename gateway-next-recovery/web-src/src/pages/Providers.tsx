import { useEffect, useMemo, useState } from 'react';
import { useMutation, useQuery } from '@tanstack/react-query';
import { ChevronDown, KeyRound, MoreHorizontal, Plus, RefreshCw, Search } from 'lucide-react';
import { api } from '../lib/api';
import { sanitize } from '../lib/format';
import type {
  InstalledPackage,
  ProviderConnection,
  ProviderConnectionInput,
  ProviderConnectionSummary,
  SubscriptionAccount,
} from '../lib/types';
import { queryClient, queryKeys, useProviderConnections, useProviders, useSubscriptions } from '../lib/queries';
import { AddConnectionDrawer, type AddConnectionResult } from './providers/AddConnectionDrawer';
import { ConnectionDetail } from './providers/ConnectionDetail';
import { ConnectionAccountPanel } from './providers/ConnectionAccountPanel';
import { LoginDrawer } from './providers/LoginDrawer';
import { PluginPage, type PluginPageAction } from './plugins/PluginPage';
import { usePreferences } from '../components/Preferences';
import { useConfirm } from '../components/Confirm';
import { relativeTime } from './models/GroupRow';
import { Badge, EmptyState, ErrorNotice, Loading } from '../components/UI';

const CAPABILITIES = ['chat', 'stream', 'tools', 'models', 'auth', 'usage', 'checkin'] as const;
const AUTH_KINDS = ['none', 'api_key', 'oauth', 'device', 'cookie', 'static_token'] as const;

type Filter = 'all' | 'active' | 'login' | 'off';

/** The import label is not part of the provider's name. */
function providerTitle(connection: ProviderConnection): string {
  return connection.display_name.replace(/^magpie · /, '');
}

export function ProvidersPage() {
  const { t, language } = usePreferences();
  const { ask, dialog } = useConfirm();
  const connections = useProviderConnections();
  const subscriptions = useSubscriptions();
  const packages = useQuery({ queryKey: ['market-packages'], queryFn: () => api.marketPackages(), retry: false });
  const summary = useQuery({
    queryKey: ['provider-connection-summary'],
    queryFn: () => api.providerConnectionSummary(),
    retry: false,
    staleTime: 15_000,
  });
  const catalogue = useProviders();
  // Read-only G6 summary. Deliberately not a route back into the old page: the
  // rows are retained for audit, not for editing or routing.
  const retirement = useQuery({ queryKey: ['retirement-preview'], queryFn: () => api.retirementPreview(), retry: false });
  /** The default entry is the catalogue picker; the raw form is an advanced path. */
  const [adding, setAdding] = useState(false);
  const [creating, setCreating] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [providerId, setProviderId] = useState('');
  const [displayName, setDisplayName] = useState('');
  const [site, setSite] = useState('');
  const [kind, setKind] = useState<'first_party' | 'package'>('first_party');
  const [implementationId, setImplementationId] = useState('openai-compatible');
  const [packageKey, setPackageKey] = useState('');
  const [fingerprint, setFingerprint] = useState('');
  const [baseUrl, setBaseUrl] = useState('');
  const [authKind, setAuthKind] = useState<ProviderConnectionInput['auth_kind']>('none');
  const [credentialRef, setCredentialRef] = useState('');
  const [secret, setSecret] = useState('');
  const [allowPrivate, setAllowPrivate] = useState(false);
  const [enabled, setEnabled] = useState(false);
  const [capabilities, setCapabilities] = useState<string[]>([]);
  const [query, setQuery] = useState('');
  const [filter, setFilter] = useState<Filter>('all');
  const [detail, setDetail] = useState<{ connection: ProviderConnection; tab?: 'models' | 'usage' | 'advanced' } | null>(null);
  const [openAccount, setOpenAccount] = useState<string | null>(null);
  const [createLogin, setCreateLogin] = useState<AddConnectionResult['login']>();
  const [actionMenu, setActionMenu] = useState<{ x: number; y: number; connection: ProviderConnection; kind: 'plugin' | 'card' } | null>(null);
  const [pluginPage, setPluginPage] = useState<{ packageId: string; title: string; action: PluginPageAction } | null>(null);
  useEffect(() => {
    if (!actionMenu) return;
    const close = () => setActionMenu(null);
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return;
      close();
      // Return focus to the button that opened the menu; keyboard users must
      // not be dropped at the top of the document after a cancelled action.
      document.querySelector<HTMLButtonElement>(`[data-testid="connection-more-${actionMenu.connection.id}"]`)?.focus();
    };
    // Defer registration so the click that opened the menu does not immediately
    // close it again.
    const id = window.setTimeout(() => {
      window.addEventListener('click', close);
      window.addEventListener('scroll', close, true);
      window.addEventListener('keydown', onKey);
    }, 0);
    return () => {
      window.clearTimeout(id);
      window.removeEventListener('click', close);
      window.removeEventListener('scroll', close, true);
      window.removeEventListener('keydown', onKey);
    };
  }, [actionMenu]);

  const installed = packages.data?.packages ?? [];
  const selectedPackage: InstalledPackage | undefined = useMemo(
    () => installed.find(pkg => `${pkg.package}@${pkg.version}` === packageKey),
    [installed, packageKey],
  );
  const accounts = useMemo(() => {
    const map = new Map<string, SubscriptionAccount>();
    for (const account of subscriptions.data ?? []) map.set(account.id, account);
    return map;
  }, [subscriptions.data]);
  const summaries = useMemo(() => {
    const map = new Map<string, ProviderConnectionSummary>();
    for (const row of summary.data?.connections ?? []) map.set(row.connection_id, row);
    return map;
  }, [summary.data]);

  const create = useMutation({
    mutationFn: (input: ProviderConnectionInput) => api.createProviderConnection(input),
    onSuccess: data => {
      setNotice(t('providerCreated', { name: data.display_name }));
      setCreating(false);
      setProviderId('');
      setDisplayName('');
      setSite('');
      setBaseUrl('');
      setCredentialRef('');
      setSecret('');
      setCapabilities([]);
      void queryClient.invalidateQueries({ queryKey: queryKeys.providerConnections });
      void queryClient.invalidateQueries({ queryKey: ['provider-connection-summary'] });
    },
  });
  const createFromLogin = useMutation({
    mutationFn: (input: ProviderConnectionInput) => api.createProviderConnection(input),
    onSuccess: async (connection, input) => {
      setNotice(t('providerCreated', { name: connection.display_name }));
      void queryClient.invalidateQueries({ queryKey: queryKeys.providerConnections });
      if (input.enabled && input.capabilities?.includes('models')) {
        try {
          const models = await api.syncProviderConnection(connection.id);
          setNotice(t('addConnectionSynced', { count: models.length }));
        } catch (failure) {
          const code = failure instanceof Error ? failure.message : t('error');
          setNotice(t('addConnectionSyncFailed', { code: sanitize(code) }));
        }
      }
      void queryClient.invalidateQueries({ queryKey: ['provider-connection-summary'] });
    },
  });
  const update = useMutation({
    mutationFn: (input: { id: string; enabled?: boolean; checkin_enabled?: boolean }) => api.updateProviderConnection(input.id, {
      ...(input.enabled === undefined ? {} : { enabled: input.enabled }),
      ...(input.checkin_enabled === undefined ? {} : { checkin_enabled: input.checkin_enabled }),
    }),
    onSuccess: (data, input) => {
      setNotice(input.enabled !== undefined
        ? t(input.enabled ? 'providerEnabled' : 'providerDisabled')
        : t(data.checkin_enabled ? 'autoCheckinOn' : 'autoCheckinOff'));
      void queryClient.invalidateQueries({ queryKey: queryKeys.providerConnections });
    },
  });
  const sync = useMutation({
    mutationFn: (id: string) => api.syncProviderConnection(id),
    onSuccess: (models, id) => {
      setNotice(t('providerSynced', { count: models.length }));
      void queryClient.invalidateQueries({ queryKey: ['connection-models', id] });
      void queryClient.invalidateQueries({ queryKey: ['provider-connection-summary'] });
    },
  });
  const remove = useMutation({
    mutationFn: (id: string) => api.deleteProviderConnection(id),
    onSuccess: () => {
      setOpenAccount(null);
      setDetail(null);
      void queryClient.invalidateQueries({ queryKey: queryKeys.providerConnections });
      void queryClient.invalidateQueries({ queryKey: ['provider-connection-summary'] });
    },
  });
  const pluginActions = useQuery({ queryKey: ['plugin-actions'], queryFn: () => api.pluginActions(), staleTime: 30_000 });
  const providerActions = (pluginActions.data?.actions ?? []).filter(action => action.menu === 'provider');

  function handleAdded(result: AddConnectionResult) {
    setAdding(false);
    setNotice(result.notice);
    void queryClient.invalidateQueries({ queryKey: queryKeys.providerConnections });
    void queryClient.invalidateQueries({ queryKey: ['provider-connection-summary'] });
    if (result.login) {
      createFromLogin.reset();
      setCreateLogin(result.login);
    }
  }

  function submit(event: React.FormEvent) {
    event.preventDefault();
    create.mutate({
      provider_id: providerId.trim(),
      display_name: displayName.trim(),
      site: site.trim() || null,
      implementation_kind: kind,
      implementation_id: kind === 'first_party' ? implementationId.trim() : null,
      package: kind === 'package' && selectedPackage
        ? {
          name: selectedPackage.package,
          version: selectedPackage.version,
          sha256: selectedPackage.sha256,
          execution_fingerprint: fingerprint.trim(),
        }
        : null,
      base_url: baseUrl.trim() || null,
      allow_private: allowPrivate,
      auth_kind: authKind,
      credential_ref: credentialRef.trim() || null,
      secret: secret || null,
      capabilities,
      enabled,
    });
  }

  const list = connections.data ?? [];
  /**
   * Providers served by two different implementations at once. Several
   * connections per provider are legitimate (separate accounts/sites), but a
   * bare model name then resolves ambiguously, which the operator should see
   * rather than discover at call time.
   */
  const splitProviders = useMemo(() => {
    const byProvider = new Map<string, Set<string>>();
    for (const connection of list) {
      if (!connection.enabled) continue;
      const impl = connection.implementation_kind === 'package'
        ? `pkg:${connection.package_name ?? ''}`
        : `fp:${connection.implementation_id ?? ''}`;
      const set = byProvider.get(connection.provider_id) ?? new Set<string>();
      set.add(impl);
      byProvider.set(connection.provider_id, set);
    }
    return [...byProvider.entries()].filter(([, impls]) => impls.size > 1).map(([id]) => id);
  }, [list]);
  const rows = useMemo(() => {
    const needle = query.trim().toLocaleLowerCase();
    return list
      .map(connection => {
        const account = accounts.get(connection.credential_ref ?? '');
        const needsLogin = connection.enabled && !connection.credential_ref && connection.auth_kind !== 'none'
          && connection.status !== 'ready';
        const expired = account?.status === 'expired' || account?.status === 'invalid';
        return { connection, account, summary: summaries.get(connection.id), needsLogin: needsLogin || expired, expired };
      })
      .filter(row => {
        if (filter === 'active' && !row.connection.enabled) return false;
        if (filter === 'off' && row.connection.enabled) return false;
        if (filter === 'login' && !row.needsLogin) return false;
        if (!needle) return true;
        return [row.connection.display_name, row.connection.provider_id, row.connection.site ?? '', row.account?.name ?? '']
          .join(' ').toLocaleLowerCase().includes(needle);
      })
      .sort((a, b) => a.connection.provider_id.localeCompare(b.connection.provider_id)
        || a.connection.display_name.localeCompare(b.connection.display_name));
  }, [list, accounts, summaries, query, filter]);
  const enabledRows = rows.filter(row => row.connection.enabled);
  const disabledRows = rows.filter(row => !row.connection.enabled);
  const totalModels = [...summaries.values()].reduce((sum, row) => sum + row.models, 0);
  const needsLogin = list.filter(connection => {
    const account = accounts.get(connection.credential_ref ?? '');
    const expired = account?.status === 'expired' || account?.status === 'invalid';
    return expired || (connection.enabled && !connection.credential_ref && connection.auth_kind !== 'none'
      && connection.status !== 'ready');
  }).length;
  const activeConnections = list.filter(connection => connection.enabled).length;

  function rowAction(connection: ProviderConnection, tab?: 'models' | 'usage' | 'advanced') {
    setDetail({ connection, tab });
  }

  const renderRow = ({ connection, account, summary: counts, needsLogin: needs }: {
    connection: ProviderConnection;
    account?: SubscriptionAccount;
    summary?: ProviderConnectionSummary;
    needsLogin: boolean;
    expired?: boolean;
  }) => {
    // Imported account names carry `magpie · <provider> · `; the row already
    // names the provider, so only the person/account part is useful.
    const accountWho = account
      ? account.name.replace(/^magpie · [^·]+ · /, '').replace(/^magpie · [^·]+$/, '').trim()
      : '';
    const accountState = account
      ? account.status === 'active' ? t('providerAccountActive')
        : account.status === 'expired' ? t('providerAccountExpired')
          : account.status === 'unknown' ? t('providerAccountUnknown') : account.status
      : '';
    const title = providerTitle(connection);
    const disclosure = account
      ? [accountWho || t('providerAccountShort'), accountState].filter(Boolean).join(' · ')
      : connection.auth_kind === 'none'
        ? t('providerNoCredential')
        : connection.status === 'ready' ? t('providerKeyConfigured') : t('providerSignIn');
    const isOpen = openAccount === connection.id;
    // One highlighted action per card, in the order the operator can act on.
    // The badge is a label, not a button: an error or a disabled checkbox must
    // not silently become the card's primary action.
    const modelCount = counts?.models ?? 0;
    let primary: { key: string; label: string; testId: string; run: () => void } = {
      key: 'models',
      label: t('providerPrimaryViewModels'),
      testId: `connection-primary-models-${connection.id}`,
      run: () => rowAction(connection, 'models'),
    };
    if (connection.status === 'error' || connection.last_error) {
      primary = {
        key: 'reason', label: t('providerPrimaryViewReason'),
        testId: `connection-primary-reason-${connection.id}`,
        run: () => rowAction(connection, 'advanced'),
      };
    } else if (!connection.enabled) {
      primary = {
        key: 'disabled', label: t('providerPrimaryDisabled'),
        testId: `connection-primary-disabled-${connection.id}`,
        run: () => rowAction(connection, 'advanced'),
      };
    } else if (connection.implementation_kind === 'package' && !installed.some(pkg => pkg.package === connection.package_name && pkg.version === connection.package_version)) {
      primary = {
        key: 'diagnose', label: t('providerPrimaryDiagnose'),
        testId: `connection-primary-diagnose-${connection.id}`,
        run: () => rowAction(connection, 'advanced'),
      };
    } else if (needs) {
      primary = {
        key: 'signin', label: t('providerPrimarySignIn'),
        testId: `connection-primary-signin-${connection.id}`,
        run: () => setOpenAccount(isOpen ? null : connection.id),
      };
    } else if (modelCount === 0) {
      primary = {
        key: 'sync', label: t('providerPrimaryRetrySync'),
        testId: `connection-primary-sync-${connection.id}`,
        run: () => sync.mutate(connection.id),
      };
    }
    const issue = connection.status === 'error' && connection.last_error
      ? t('providerStatusErrorHint', { code: sanitize(connection.last_error) })
      : !connection.enabled ? t('providerIssueDisabled')
        : modelCount === 0 ? t('providerIssueNoModels')
          : needs ? t('providerNeedsLogin') : '';
    return <article key={connection.id} className={`panel entity-card${connection.enabled ? '' : ' off'}`}
      data-testid={`connection-${connection.id}`}
      onContextMenu={event => {
        if (!providerActions.length) return;
        event.preventDefault();
        setActionMenu({ x: event.clientX, y: event.clientY, connection, kind: 'plugin' });
      }}>
      <div className="entity-icon">
        <span className="entity-avatar" aria-hidden="true">{title.slice(0, 2).toUpperCase()}</span>
      </div>
      <div className="entity-content">
        <div className="entity-head">
          <div className="entity-title">
            <button type="button" className="entity-name" data-testid={`connection-open-${connection.id}`}
              onClick={() => rowAction(connection, 'models')}>
              {title}
            </button>
            {connection.status !== 'ready' && <span title={connection.status === 'error' && connection.last_error
              ? t('providerStatusErrorHint', { code: sanitize(connection.last_error) })
              : undefined}
              data-testid={connection.status === 'error' && connection.last_error ? `connection-error-${connection.id}` : undefined}>
              <Badge tone={connection.status === 'error' ? 'bad' : 'warning'}>
                {connection.status === 'error' ? t('providerStatusError')
                  : connection.status === 'unconfigured' ? t('providerStatusUnconfigured') : t('providerStatusDisabled')}
              </Badge>
            </span>}
          </div>
          <div className="entity-controls">
            <label className="entity-switch" title={t('sourceEnabled')}>
              <input type="checkbox" checked={connection.enabled} disabled={update.isPending}
                aria-label={`${t('sourceEnabled')} ${connection.display_name}`}
                data-testid={`connection-switch-${connection.id}`}
                onChange={() => update.mutate({ id: connection.id, enabled: !connection.enabled })} />
            </label>
          </div>
        </div>
        <p className="entity-summary">
          {connection.provider_id.toLocaleLowerCase() !== title.toLocaleLowerCase() && <code>{connection.provider_id}</code>}
          {connection.provider_id.toLocaleLowerCase() !== title.toLocaleLowerCase() && ' · '}
          {connection.site && <>{connection.site} · </>}
          {t('providerModelCount', { count: counts?.models ?? 0 })}
          {' · '}
          {counts?.last_synced_at != null
            ? t('providerLastSync', { when: relativeTime(counts.last_synced_at, language) })
            : t('providerNeverSynced')}
        </p>
        {issue && <p className="entity-issue" data-testid={`connection-issue-${connection.id}`}>{issue}</p>}
        <div className="entity-foot">
          <button type="button" className="entity-disclosure" aria-expanded={isOpen}
            data-testid={`connection-account-open-${connection.id}`}
            onClick={() => setOpenAccount(isOpen ? null : connection.id)}>
            <KeyRound size={14} />
            <span data-testid={`connection-account-${connection.id}`}>{disclosure}</span>
            <ChevronDown size={14} className={isOpen ? 'entity-chevron open' : 'entity-chevron'} />
          </button>
          <div className="entity-extra">
            <button type="button" className="button button-small button-primary entity-primary"
              data-testid={primary.testId} onClick={primary.run}
              disabled={sync.isPending && primary.key === 'sync'}>
              {primary.key === 'sync' && <RefreshCw size={13} className={sync.isPending ? 'spin' : undefined} />}
              {primary.label}
            </button>
            <button type="button" className="icon-button" title={t('providerMoreAction')}
              aria-label={`${t('providerMoreAction')} ${title}`}
              data-testid={`connection-more-${connection.id}`}
              onClick={event => {
                event.stopPropagation();
                // Keyboard/programmatic activation reports clientX/Y = 0. Anchor
                // the menu to the button itself so it never jumps to the corner
                // and covers the sidebar.
                const rect = event.currentTarget.getBoundingClientRect();
                setActionMenu({ x: Math.max(8, rect.right - 180), y: rect.bottom + 6, connection, kind: 'card' });
              }}>
              <MoreHorizontal size={15} />
            </button>
          </div>
        </div>
        {isOpen && <ConnectionAccountPanel
          connection={connection}
          account={account}
          packages={installed}
          catalogue={catalogue.data?.providers ?? []}
          onChanged={() => {
            void queryClient.invalidateQueries({ queryKey: queryKeys.providerConnections });
            void queryClient.invalidateQueries({ queryKey: ['provider-connection-summary'] });
            void queryClient.invalidateQueries({ queryKey: ['subscriptions'] });
          }} />}
      </div>
    </article>;
  };

  return <div className="page stack">
    <div className="page-heading">
      <div>
        <h1>{t('providers')}</h1>
        <p>{t('providersHint')}</p>
      </div>
      <button type="button" className="button button-primary" data-testid="provider-new" onClick={() => setAdding(true)}>
        <Plus size={14} />{t('providerNew')}
      </button>
    </div>
    <div className="stats-grid provider-stats">
      <div className="stat-card"><span className="stat-label">{t('providers')}</span><strong>{list.length}</strong></div>
      <div className="stat-card"><span className="stat-label">{t('providerActiveStat')}</span><strong>{activeConnections}</strong></div>
      <div className="stat-card"><span className="stat-label">{t('providerModelsStat')}</span><strong>{totalModels}</strong></div>
      <div className="stat-card"><span className="stat-label">{t('providerNeedsLoginStat')}</span><strong>{needsLogin}</strong></div>
    </div>
    {notice && <p className="notice" role="status">{notice}</p>}
    {retirement.data?.legacy_present && <details className="panel stack" data-testid="retirement-preview">
      <summary><strong>{t('retirementTitle')}</strong></summary>
      <p className="hint">{t('retirementHint')}</p>
      <p>{t('retirementRows', {
        sources: retirement.data.legacy.sources,
        models: retirement.data.legacy.source_models,
        accounts: retirement.data.legacy.source_accounts,
      })}</p>
      {(retirement.data.legacy.alias_legacy_targets > 0 || retirement.data.legacy.group_legacy_members > 0) &&
        <p className="hint hint-warn">{t('retirementReferences', {
          aliases: retirement.data.legacy.alias_legacy_targets,
          groups: retirement.data.legacy.group_legacy_members,
        })}</p>}
      <p className="hint">{t('retirementAccounts', {
        total: retirement.data.accounts.total,
        bound: retirement.data.accounts.bound_to_connections,
        legacy: retirement.data.accounts.bound_to_legacy_sources,
      })}</p>
      <p className="hint">{t('retirementConnections', {
        total: retirement.data.connections.total,
        enabled: retirement.data.connections.enabled,
        models: retirement.data.connections.models,
      })}</p>
      <p className="hint">{t('retirementNoCredentials')}</p>
    </details>}
    {splitProviders.length > 0 && <p className="hint hint-warn" data-testid="provider-split-warning">
      {t('providerSplitImpl', { providers: splitProviders.join('、') })}
    </p>}
    {adding && <AddConnectionDrawer onClose={() => setAdding(false)} onCreated={handleAdded} />}
    <div className="provider-toolbar">
      <label className="provider-search">
        <Search size={14} aria-hidden="true" />
        <input value={query} onChange={event => setQuery(event.target.value)}
          placeholder={t('providerSearchPlaceholder')} aria-label={t('providerSearchPlaceholder')} />
      </label>
      <div className="filter-chips" role="group" aria-label={t('providers')}>
        {(['all', 'active', 'login', 'off'] as Filter[]).map(item => <button key={item} type="button"
          className={filter === item ? 'chip active' : 'chip'}
          onClick={() => setFilter(item)}>
          {t(item === 'all' ? 'providerFilterAll' : item === 'active' ? 'providerFilterActive'
            : item === 'login' ? 'providerFilterLogin' : 'providerFilterOff')}
        </button>)}
      </div>
    </div>
    {connections.error && <ErrorNotice error={connections.error} retry={() => { void connections.refetch(); }} />}
    {connections.isPending ? <Loading /> : !list.length
      ? <EmptyState title={t('providers')} description={t('providerEmpty')} />
      : rows.length === 0
        ? <p className="hint">{t('providerNoMatches')}</p>
        : filter === 'all'
          ? <>
            <div className="entity-grid">{enabledRows.map(renderRow)}</div>
            {disabledRows.length > 0 && <details className="provider-off-fold">
              <summary>{t('providerOffCount', { count: disabledRows.length })}</summary>
              <div className="entity-grid">{disabledRows.map(renderRow)}</div>
            </details>}
          </>
          : <div className="entity-grid">{rows.map(renderRow)}</div>}
    <div className="actions">
      <button type="button" className="button button-small" data-testid="provider-advanced-toggle"
        onClick={() => setCreating(value => !value)} aria-expanded={creating}>
        <ChevronDown size={13} className={creating ? 'category-chevron open' : 'category-chevron'} />
        {t('addConnectionAdvanced')}
      </button>
    </div>
    {creating && <form className="panel stack" data-testid="provider-create" onSubmit={submit}>
      <h2>{t('addConnectionAdvanced')}</h2>
      <p className="hint">{t('addConnectionAdvancedHint')}</p>
      <div className="grid-2">
        <label className="field"><span>Provider ID</span><input value={providerId} onChange={event => setProviderId(event.target.value)} placeholder="river" required maxLength={64} /></label>
        <label className="field"><span>{t('sourceName')}</span><input value={displayName} onChange={event => setDisplayName(event.target.value)} required maxLength={120} /></label>
        <label className="field"><span>{t('providerImplementation')}</span>
          <select value={kind} onChange={event => setKind(event.target.value as 'first_party' | 'package')}>
            <option value="first_party">{t('providerFirstParty')}</option>
            <option value="package">{t('providerPackage')}</option>
          </select>
        </label>
        {kind === 'first_party'
          ? <label className="field"><span>{t('providerImplementationId')}</span><input value={implementationId} onChange={event => setImplementationId(event.target.value)} required maxLength={64} /></label>
          : <label className="field"><span>{t('providerPackageSelect')}</span>
            <select value={packageKey} onChange={event => {
              setPackageKey(event.target.value);
              const picked = installed.find(pkg => `${pkg.package}@${pkg.version}` === event.target.value);
              setFingerprint(picked?.execution_fingerprint ?? '');
            }} required>
              <option value="">—</option>
              {installed.map(pkg => <option key={pkg.id} value={`${pkg.package}@${pkg.version}`}>{pkg.package} {pkg.version}</option>)}
            </select>
          </label>}
        <label className="field"><span>{t('providerSite')}</span><input value={site} onChange={event => setSite(event.target.value)} placeholder="qoder.com" maxLength={120} /></label>
        <label className="field"><span>{t('baseUrl')}</span><input value={baseUrl} onChange={event => setBaseUrl(event.target.value)} placeholder="https://api.example.com/v1" /></label>
        {kind === 'package' && <label className="field"><span>{t('providerFingerprint')}</span><input value={fingerprint} readOnly required maxLength={128} /></label>}
        <label className="field"><span>{t('authKind')}</span>
          <select value={authKind} onChange={event => setAuthKind(event.target.value as ProviderConnectionInput['auth_kind'])}>
            {AUTH_KINDS.map(value => <option key={value} value={value}>{value}</option>)}
          </select>
        </label>
        {authKind !== 'none' && <>
          <label className="field"><span>{t('providerCredentialRef')}</span><input value={credentialRef} onChange={event => setCredentialRef(event.target.value)} maxLength={128} /></label>
          <label className="field"><span>{t('providerSecret')}</span><input type="password" value={secret} onChange={event => setSecret(event.target.value)} autoComplete="new-password" /></label>
        </>}
      </div>
      <fieldset className="stack"><legend>{t('providerCapabilities')}</legend>
        <div className="check-grid">
          {CAPABILITIES.map(capability => <label className="check-label" key={capability}>
            <input type="checkbox" checked={capabilities.includes(capability)} onChange={event => setCapabilities(current =>
              event.target.checked ? [...current, capability] : current.filter(item => item !== capability))} />
            {capability}
          </label>)}
        </div>
      </fieldset>
      <label className="check-label"><input type="checkbox" checked={allowPrivate} onChange={event => setAllowPrivate(event.target.checked)} />{t('providerAllowPrivate')}</label>
      <label className="check-label"><input type="checkbox" checked={enabled} onChange={event => setEnabled(event.target.checked)} />{t('sourceEnabled')}</label>
      {create.error && <ErrorNotice error={create.error} />}
      <div className="actions">
        <button type="submit" className="button button-primary" disabled={create.isPending || !providerId.trim() || !displayName.trim()}>{t(create.isPending ? 'working' : 'providerNew')}</button>
        <button type="button" className="button" onClick={() => setCreating(false)}>{t('cancel')}</button>
      </div>
    </form>}
    {update.error && <ErrorNotice error={update.error} />}
    {createFromLogin.error && <ErrorNotice error={createFromLogin.error} retry={() => {
      if (createFromLogin.variables) createFromLogin.mutate(createFromLogin.variables);
    }} />}
    {detail && <ConnectionDetail
      key={`${detail.connection.id}:${detail.tab ?? ''}`}
      connection={detail.connection}
      summary={summaries.get(detail.connection.id)}
      initialTab={detail.tab}
      onClose={() => setDetail(null)}
      onChanged={() => {
        void queryClient.invalidateQueries({ queryKey: queryKeys.providerConnections });
        void queryClient.invalidateQueries({ queryKey: ['provider-connection-summary'] });
        void queryClient.invalidateQueries({ queryKey: ['subscriptions'] });
        setDetail(current => current ? {
          ...current,
          connection: connections.data?.find(item => item.id === current.connection.id) ?? current.connection,
        } : null);
      }} />}
    {createLogin && <LoginDrawer provider={createLogin.provider} method={createLogin.method.id}
      name={createLogin.name} onClose={() => setCreateLogin(undefined)}
      onAuthorized={account => {
        if (createLogin.draft) {
          if (account?.id) createFromLogin.mutate({ ...createLogin.draft, credential_ref: account.id });
          else setNotice(t('addConnectionAccountMissing'));
        }
        void queryClient.invalidateQueries({ queryKey: queryKeys.providerConnections });
        void queryClient.invalidateQueries({ queryKey: ['subscriptions'] });
        void queryClient.invalidateQueries({ queryKey: ['provider-connection-summary'] });
      }} />}
    {actionMenu && <div className="context-menu" role="menu" data-testid="provider-action-menu"
      style={{ left: actionMenu.x, top: actionMenu.y }}>
      {actionMenu.kind === 'card' && <>
        <button type="button" role="menuitem" className="context-menu-item"
          data-testid={`connection-menu-models-${actionMenu.connection.id}`}
          onClick={() => { rowAction(actionMenu.connection, 'models'); setActionMenu(null); }}>
          {t('models')}
        </button>
        <button type="button" role="menuitem" className="context-menu-item"
          data-testid={`connection-menu-usage-${actionMenu.connection.id}`}
          onClick={() => { rowAction(actionMenu.connection, 'usage'); setActionMenu(null); }}>
          {t('connUsage')}
        </button>
        <button type="button" role="menuitem" className="context-menu-item"
          data-testid={`connection-menu-advanced-${actionMenu.connection.id}`}
          onClick={() => { rowAction(actionMenu.connection, 'advanced'); setActionMenu(null); }}>
          {t('providerTabAdvanced')}
        </button>
        <button type="button" role="menuitem" className="context-menu-item button-danger"
          data-testid={`connection-delete-${actionMenu.connection.id}`}
          onClick={() => {
            const name = actionMenu.connection.display_name;
            const id = actionMenu.connection.id;
            setActionMenu(null);
            void ask(t('providerDeleteConfirm', { name })).then(ok => { if (ok) remove.mutate(id); });
          }}>
          {t('delete')}
        </button>
      </>}
      {providerActions.map(action => {
        const title = action.titles[language === 'zh' ? 'zh' : 'en'] ?? action.title ?? action.page_title ?? action.package;
        return <button key={`${action.package_id}:${action.id}`} type="button" role="menuitem"
          className="context-menu-item"
          onClick={() => {
            setPluginPage({
              packageId: action.package_id,
              title,
              action: {
                id: action.id,
                provider: { id: actionMenu.connection.id, name: actionMenu.connection.display_name },
              },
            });
            setActionMenu(null);
          }}>{sanitize(title)}</button>;
      })}
    </div>}
    {pluginPage && <PluginPage packageId={pluginPage.packageId} title={pluginPage.title}
      action={pluginPage.action} onClose={() => setPluginPage(null)} />}
    {dialog}
  </div>;
}
