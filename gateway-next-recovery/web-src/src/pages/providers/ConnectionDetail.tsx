import { useState } from 'react';
import { useMutation, useQuery, useQueryClient, type UseQueryResult } from '@tanstack/react-query';
import { RefreshCw, Search, ShieldCheck } from 'lucide-react';
import { api } from '../../lib/api';
import type {
  ConnectionUsage as ConnectionUsageData,
  ProviderConnection,
  ProviderConnectionSummary,
} from '../../lib/types';
import { usePreferences } from '../../components/Preferences';
import { useConfirm } from '../../components/Confirm';
import { Drawer } from '../../components/Drawer';
import { ConnectionModelChecks } from './ConnectionModelChecks';
import { Badge, ErrorNotice, Loading, StatusBadge } from '../../components/UI';
import { relativeTime } from '../models/GroupRow';
import { PluginPanels } from '../plugins/PluginPanel';

type Tab = 'models' | 'usage' | 'advanced';

export interface ConnectionDetailProps {
  connection: ProviderConnection;
  summary?: ProviderConnectionSummary;
  onClose: () => void;
  onChanged: () => void;
  initialTab?: Tab;
}

/**
 * A connection's models, usage and package facts. Account and sign-in live in
 * the card's own disclosure now, so this drawer no longer duplicates them.
 */
export function ConnectionDetail({
  connection,
  summary,
  onClose,
  onChanged,
  initialTab = 'models',
}: ConnectionDetailProps) {
  const { t, language } = usePreferences();
  const client = useQueryClient();
  const [tab, setTab] = useState<Tab>(initialTab);
  const [syncNotice, setSyncNotice] = useState<string | null>(null);
  const [modelSearch, setModelSearch] = useState('');

  const models = useQuery({
    queryKey: ['connection-models', connection.id],
    queryFn: () => api.providerConnectionModels(connection.id),
    retry: false,
    enabled: tab === 'models',
  });
  const usage = useQuery({
    queryKey: ['connection-usage', connection.id],
    queryFn: () => api.connectionUsage(connection.id),
    retry: false,
    enabled: tab === 'usage',
  });
  const autoCheckin = useMutation({
    mutationFn: (next: boolean) => api.updateProviderConnection(connection.id, { checkin_enabled: next }),
    onSuccess: onChanged,
  });
  const syncModels = useMutation({
    mutationFn: () => api.syncProviderConnection(connection.id),
    onSuccess: rows => {
      setSyncNotice(t('providerSynced', { count: rows.length }));
      void client.invalidateQueries({ queryKey: ['connection-models'] });
      void client.invalidateQueries({ queryKey: ['provider-connection-summary'] });
      onChanged();
    },
    onError: () => setSyncNotice(null),
  });

  const modelCount = models.data?.length ?? summary?.models;
  const needle = modelSearch.trim().toLocaleLowerCase();
  const filteredModels = (models.data ?? []).filter(model => !needle ||
    [model.model, model.display_name, model.owned_by].some(value => value?.toLocaleLowerCase().includes(needle)));

  return <Drawer title={connection.display_name} onClose={onClose} wide testId="connection-detail">
    <div className="provider-detail">
      <div className="provider-detail-status">
        <StatusBadge status={connection.enabled ? 'enabled' : 'disabled'} />
        <Badge tone={connection.status === 'ready' ? 'good' : connection.status === 'error' ? 'bad' : 'neutral'}>
          {connection.status === 'ready' ? t('providerStatusReady')
            : connection.status === 'error' ? t('providerStatusError')
              : connection.status === 'unconfigured' ? t('providerStatusUnconfigured') : t('providerStatusDisabled')}
        </Badge>
        <code>{connection.provider_id}</code>
        {connection.site && <span className="hint">{connection.site}</span>}
      </div>

      <div className="provider-tabs" role="tablist" aria-label={connection.display_name}>
        {(['models', 'usage', 'advanced'] as Tab[]).map(item => (
          <button key={item} type="button" role="tab" aria-selected={tab === item}
            className={tab === item ? 'provider-tab active' : 'provider-tab'}
            data-testid={`connection-tab-${item}-${connection.id}`}
            onClick={() => setTab(item)}>
            {t(item === 'models' ? 'providerTabModels' : item === 'usage' ? 'providerTabUsage' : 'providerTabAdvanced')}
          </button>
        ))}
      </div>

      {tab === 'models' && <section className="stack" data-testid={`connection-models-panel-${connection.id}`}>
        <div className="provider-detail-row">
          <div>
            <strong>{modelCount == null ? t('unknown') : t('providerModelsCount', { count: modelCount })}</strong>
            <p className="hint">{summary?.last_synced_at != null
              ? t('providerLastSync', { when: relativeTime(summary.last_synced_at, language) })
              : t('providerNeverSynced')}</p>
          </div>
          <button type="button" className="button button-small"
            disabled={!connection.enabled || !connection.capabilities.includes('models') || syncModels.isPending}
            onClick={() => { setSyncNotice(null); syncModels.mutate(); }}>
            <RefreshCw size={13} />{syncModels.isPending ? t('syncing') : t('sync')}
          </button>
        </div>
        {syncNotice && <p className="hint" role="status" data-testid={`sync-result-${connection.id}`}>{syncNotice}</p>}
        {syncModels.error && <ErrorNotice error={syncModels.error} />}
        {models.isPending ? <Loading /> : models.error ? <ErrorNotice error={models.error}
          retry={() => { void models.refetch(); }} /> : <>
          {!!models.data?.length && <label className="search-field">
            <Search size={16} />
            <input value={modelSearch} onChange={event => setModelSearch(event.target.value)}
              placeholder={t('connectionModelsSearch')} aria-label={t('connectionModelsSearch')} />
          </label>}
          <ConnectionModelChecks key={connection.revision} connection={connection} rows={filteredModels}
            filterKey={needle} empty={models.data?.length ? t('catalogueEmptyFilter')
              : connection.implementation_kind === 'package' ? t('noModelsPackage') : t('noModels')} />
        </>}
      </section>}

      {tab === 'usage' && <section className="stack" data-testid={`connection-usage-panel-${connection.id}`}>
        <ConnectionUsage connection={connection} usage={usage} />
      </section>}

      {tab === 'advanced' && <section className="stack" data-testid={`connection-advanced-panel-${connection.id}`}>
        <dl className="provider-facts">
          <dt>{t('providerImplementation')}</dt>
          <dd><code>{connection.implementation_kind === 'package'
            ? `${connection.package_name ?? ''}@${connection.package_version ?? ''}`
            : connection.implementation_id ?? 'first_party'}</code></dd>
          {connection.base_url && <dt>{t('baseUrl')}</dt>}
          {connection.base_url && <dd><code>{connection.base_url}</code></dd>}
          {connection.execution_fingerprint && <dt>{t('providerFingerprint')}</dt>}
          {connection.execution_fingerprint && <dd><code>{connection.execution_fingerprint}</code></dd>}
          <dt>{t('providerCapabilities')}</dt>
          <dd className="badges">{(connection.capabilities.length ? connection.capabilities : ['none']).map(capability =>
            <Badge key={capability} tone="neutral">{capability}</Badge>)}</dd>
        </dl>
        {connection.last_error && <p className="hint hint-warn">{t('providerStatusErrorHint', { code: connection.last_error })}</p>}
        {connection.capabilities.includes('checkin') && <label className="check-label" title={t('autoCheckinHint')}>
          <input type="checkbox" checked={connection.checkin_enabled} disabled={autoCheckin.isPending}
            data-testid={`connection-checkin-${connection.id}`}
            onChange={() => autoCheckin.mutate(!connection.checkin_enabled)} />
          {t('autoCheckin')}
        </label>}
        {autoCheckin.error && <ErrorNotice error={autoCheckin.error} />}
      </section>}

      <PluginPanels slot="provider" />
    </div>
  </Drawer>;
}

/** Usage windows and check-in for one connection, read from the cache. */
function ConnectionUsage({ connection, usage }: {
  connection: ProviderConnection;
  usage: UseQueryResult<ConnectionUsageData>;
}) {
  const { t } = usePreferences();
  const client = useQueryClient();
  const { ask, dialog } = useConfirm();
  const [refreshNotice, setRefreshNotice] = useState<string | null>(null);
  const refresh = useMutation({
    mutationFn: () => api.refreshConnectionUsage(connection.id),
    onSuccess: data => {
      client.setQueryData(['connection-usage', connection.id], data);
      // `readable` only says a reader could exist (a package connection is
      // always "readable"), not that this refresh produced a reading. Say what
      // actually came back instead of a blanket "read again".
      const gotReading = data?.read_at != null || (data?.windows?.length ?? 0) > 0;
      setRefreshNotice(t(gotReading ? 'usageRefreshed' : data?.readable ? 'usageUnavailable' : 'usageNoReader'));
    },
    onError: () => setRefreshNotice(null),
  });
  const checkin = useMutation({ mutationFn: () => api.connectionCheckin(connection.id) });
  const action = useMutation({ mutationFn: (actionId: string) => api.connectionAction(connection.id, actionId) });
  if (usage.isPending) return <Loading />;
  if (usage.error) return <p className="hint">{t('usageUnavailable')}</p>;
  const windows = usage.data?.windows ?? [];
  return <>
    {windows.map((window, i) => <div className="model-row" key={i}>
      <code>{window.name}</code>
      <span className="hint">{window.display ?? (window.used != null ? `${Math.round(window.used)}%` : '')}</span>
      {window.aside && <Badge tone="neutral">{t('usageAside')}</Badge>}
    </div>)}
    {!windows.length && <p className="hint">
      {t(!usage.data?.readable ? 'usageNoReader' : usage.data.read_at == null ? 'usageNotReadYet' : 'usageUnavailable')}
    </p>}
    {usage.data?.summary?.spent && <p className="hint">{t('usageSpent')}</p>}
    <p className="hint">{t('usageProvenance', {
      source: usage.data?.provenance === 'package'
        ? t('usageFromPackage')
        : usage.data?.provenance?.startsWith('borrowed:')
          ? t('usageFromBorrowed', { package: usage.data.provenance.slice('borrowed:'.length) })
          : t('usageFromNone'),
    })}</p>
    <div className="actions">
      <button type="button" className="button button-small" disabled={refresh.isPending}
        data-testid={`connection-usage-refresh-${connection.id}`}
        onClick={() => {
          // With no reader the API answers with the same empty document, so a
          // real round-trip changed nothing on screen. Say why instead.
          if (!usage.data?.readable) { setRefreshNotice(t('usageNoReader')); return; }
          setRefreshNotice(null);
          refresh.mutate();
        }}>
        {refresh.isPending ? t('loading') : t('usageRefresh')}
      </button>
      {connection.capabilities.includes('checkin') && <button type="button" className="button button-small" disabled={checkin.isPending} onClick={() => checkin.mutate()}>
        <ShieldCheck size={13} />{t('checkinNow')}
      </button>}
      {(usage.data?.actions ?? []).map(item => <button key={item.id} type="button" className="button button-small"
        disabled={action.isPending}
        data-testid={`usage-action-${connection.id}-${item.id}`}
        onClick={() => {
          const run = () => action.mutate(item.id, {
            onSuccess: data => {
              const url = data?.result?.url;
              if (url) window.open(url, '_blank', 'noopener');
            },
          });
          if (item.confirm) { void ask(item.confirm).then(ok => { if (ok) run(); }); return; }
          run();
        }}>{item.label}</button>)}
    </div>
    {refreshNotice && <p className="hint" role="status" data-testid={`usage-refresh-result-${connection.id}`}>{refreshNotice}</p>}
    {action.data?.result?.message && <p className="hint">{action.data.result.message}</p>}
    {refresh.error && <ErrorNotice error={refresh.error} />}
    {action.error && <ErrorNotice error={action.error} />}
    {dialog}
  </>;
}
