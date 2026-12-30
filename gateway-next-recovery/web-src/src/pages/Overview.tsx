import { useState } from 'react';
import { ArrowUpRight, CheckCircle2, Circle, KeyRound, Network, Play, Radio, Route } from 'lucide-react';
import type { ComponentType } from 'react';
import { useQuery } from '@tanstack/react-query';
import { useAllowanceOutlook, useHealth, useInsights, useKeys, useProviderConnections } from '../lib/queries';
import { api } from '../lib/api';
import { usePreferences } from '../components/Preferences';
import { formatDate } from '../lib/format';
import { Badge, EmptyState, ErrorNotice, Loading, PageHeading, RefreshButton, StatusBadge } from '../components/UI';
import { HealthPanel } from './overview/HealthPanel';
import { AllowancePanel } from './overview/AllowancePanel';
import { AgentPanel, OccupancyPanel, PipelinePanel } from './overview/InsightsPanels';
import { WindowSwitch } from './overview/insightsBase';
import type { InsightsWindowKey } from '../lib/types';
import type { MessageKey } from '../i18n';

/**
 * What the gateway is doing, not what is in the database.
 *
 * This page used to end with the same `ActivityTable` the history page renders,
 * which made a page about "now" into a second copy of "what happened, one row at
 * a time". The detailed records live on their own page; here the traffic is a
 * shape — a strip of recent calls whose height is duration and whose colour is
 * the outcome, plus per-model occupancy.
 */
export function OverviewPage() {
  const { t, language } = usePreferences();
  const health = useHealth(); const connections = useProviderConnections(); const keys = useKeys();
  // One window drives both panels: a strip showing an hour beside a table
  // showing a day is the kind of mismatch nobody notices until they act on it.
  const [window, setWindow] = useState<InsightsWindowKey>('24h');
  const insights = useInsights(window);
  // Live state, not a statistic: which allowance is about to lapse.
  const allowances = useAllowanceOutlook();
  const enabled = connections.data?.filter(connection => connection.enabled);
  const modelSummary = useQuery({
    queryKey: ['provider-connection-summary'],
    queryFn: ({ signal }) => api.providerConnectionSummary(signal),
    retry: false,
    staleTime: 15_000,
  });
  const counted = enabled?.filter(connection => connection.capabilities.includes('models'));
  const byConnection = new Map(modelSummary.data?.connections.map(row => [row.connection_id, row.models]));
  // An incomplete summary is unknown, not a successful count of zero.
  const routes = counted?.every(connection => byConnection.has(connection.id))
    ? counted.reduce((total, connection) => total + (byConnection.get(connection.id) ?? 0), 0)
    : undefined;
  const stats: { label: MessageKey; value: number | undefined; icon: ComponentType<{ size?: number }> }[] = [
    { label: 'activeSources', value: enabled?.length, icon: Network },
    { label: 'availableModels', value: routes, icon: Route },
    { label: 'activeKeys', value: keys.data?.filter(key => key.enabled).length, icon: KeyRound },
    { label: 'recordedRequests', value: health.data?.requests, icon: Radio },
  ];
  const refresh = () => {
    void health.refetch(); void connections.refetch(); void keys.refetch();
    void insights.refetch(); void allowances.refetch(); void modelSummary.refetch();
  };
  return <div className="page stack">
    <section className="brand-banner"><div><p className="brand-kicker mono">{t('overviewKicker')}</p><h1>{t('overviewBrandTitle')}</h1><p>{t('overviewBrandDesc')}</p></div><div className="brand-orbit" aria-hidden="true"><span /><i /><b /></div></section>
    <PageHeading title={t('overview')} description={t('overviewDesc')}>
      {/* Auto-refresh is stated, not silent: a panel that shows "0 running" is
          only trustworthy if the reader knows when it was measured. Both controls
          about time sit together. */}
      <span className="hint" data-testid="insights-freshness">
        {insights.isFetching
          ? t('insightsRefreshing')
          : insights.dataUpdatedAt
            ? t('insightsUpdatedAt', { time: formatDate(insights.dataUpdatedAt, language, t('unknown')) })
            : ''}
      </span>
      <WindowSwitch value={window} onChange={setWindow} />
      <RefreshButton refresh={refresh} busy={health.isFetching || connections.isFetching || keys.isFetching || insights.isFetching || modelSummary.isFetching} />
    </PageHeading>
    <div className="stats-grid">{stats.map(({ label, value, icon: Icon }) => <div className="stat-card" key={label}><span className="stat-icon"><Icon size={18} /></span><span className="stat-label">{t(label)}</span><strong>{value == null ? '—' : value.toLocaleString()}</strong><span className="sr-only">{value == null ? t('unknown') : ''}</span></div>)}</div>
    {/* The model count is the one statistic that needs a second read. When that
        read fails the card keeps its "—" (unknown is the honest value) and the
        reason sits directly under it, so the operator is not left thinking the
        gateway has zero models. The page-level notice below covers the other
        three reads; this one is stated where the number would have been. */}
    {modelSummary.error && <ErrorNotice error={modelSummary.error} retry={() => { void modelSummary.refetch(); }} />}
    {(health.error || connections.error || keys.error) && <ErrorNotice error={health.error || connections.error || keys.error} retry={refresh} />}

    {/* The pipeline comes first: it is the page's actual subject. */}
    <PipelinePanel
      data={insights.data} error={insights.error} pending={insights.isPending}
      onRetry={() => { void insights.refetch(); }}
    />

    <div className="overview-grid">
      <div className="stack">
        <OccupancyPanel
          data={insights.data} error={insights.error} pending={insights.isPending}
          onRetry={() => { void insights.refetch(); }}
        />
        {/* Under occupancy: the left column answers "what is happening", and an
            allowance about to lapse is part of that answer. */}
        <AllowancePanel
          data={allowances.data} error={allowances.error} pending={allowances.isPending}
          onRetry={() => { void allowances.refetch(); }}
        />
        <Onboarding
          hasSource={Boolean(connections.data?.some(connection => connection.enabled))}
          hasKey={Boolean(keys.data?.some(key => key.enabled))}
          hasRequest={Boolean(insights.data?.real_successes)}
        />
      </div>
      <div className="stack">
        <HealthPanel query={health} />
        {/* Who is using it, next to what it is: both answer "what is my gateway
            doing" without opening the history table. */}
        <AgentPanel
          data={insights.data} error={insights.error} pending={insights.isPending}
          onRetry={() => { void insights.refetch(); }}
        />
        <ConnectionSummary connections={connections.data ?? []} pending={connections.isPending} error={connections.error}
          onRetry={() => { void connections.refetch(); }} />
      </div>
    </div>
  </div>;
}

/**
 * A short inventory, not a management surface. Adding and approving a
 * connection happens on the Providers page; this panel only answers
 * "do I have connections, and are they configured".
 */
function ConnectionSummary({ connections, pending, error, onRetry }: {
  connections: import('../lib/types').ProviderConnection[];
  pending: boolean;
  error: unknown;
  onRetry: () => void;
}) {
  const { t } = usePreferences();
  return <section className="panel" data-testid="overview-sources">
    <div className="section-heading">
      <h2>{t('providers')}</h2>
      <a className="text-link" href="#providers">{t('viewAll')}<ArrowUpRight size={14} /></a>
    </div>
    {error ? <ErrorNotice error={error} retry={onRetry} />
      : pending ? <Loading />
        : !connections.length ? <EmptyState title={t('providerEmpty')} description={t('providersHint')} />
          : <div className="overview-source-list">{connections.slice(0, 4).map(connection => <div className="overview-source" key={connection.id}><Network size={17} /><div><strong>{connection.display_name}</strong><span><code>{connection.provider_id}</code>{connection.site ? ` · ${connection.site}` : ''}</span></div><div className="badges"><StatusBadge status={connection.enabled ? 'ok' : 'disabled'} /></div></div>)}</div>}
  </section>;
}

export interface OnboardingProps { hasSource: boolean; hasKey: boolean; hasRequest: boolean }
function Onboarding({ hasSource, hasKey, hasRequest }: OnboardingProps) {
  const { t } = usePreferences();
  const steps: { title: MessageKey; description: MessageKey; href: string; done: boolean; icon: typeof Network }[] = [
    { title: 'stepSource', description: 'stepSourceDesc', href: '#providers', done: hasSource, icon: Network },
    { title: 'stepTest', description: 'stepTestDesc', href: '#providers', done: hasRequest, icon: Play },
    { title: 'stepKey', description: 'stepKeyDesc', href: '#keys', done: hasKey, icon: KeyRound },
  ];
  return <section className="panel onboarding"><div className="section-heading"><div><h2>{t('getStarted')}</h2><p>{t('setupHint')}</p></div><Badge tone="accent">{steps.filter(step => step.done).length} / 3</Badge></div>
    <div className="setup-steps">{steps.map(({ title, description, href, done, icon: Icon }) => <a key={title} href={href} className="setup-step"><span className="step-icon"><Icon size={17} /></span><div><strong>{t(title)}</strong><p>{t(description)}</p></div>{done ? <CheckCircle2 size={18} className="text-success" aria-label={t('completed')} /> : <Circle size={18} className="text-muted" aria-hidden="true" />}</a>)}</div>
  </section>;
}
