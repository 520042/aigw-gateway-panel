import { useState } from 'react';
import { ArrowUpRight, CheckCircle2, Circle, KeyRound, Network, Play, Radio, Route } from 'lucide-react';
import type { ComponentType } from 'react';
import { useHealth, useInsights, useKeys, useSources } from '../lib/queries';
import { usePreferences } from '../components/Preferences';
import { formatDate } from '../lib/format';
import { Badge, EmptyState, ErrorNotice, Loading, PageHeading, RefreshButton, StatusBadge } from '../components/UI';
import { HealthPanel } from './overview/HealthPanel';
import { OccupancyPanel, PipelinePanel } from './overview/InsightsPanels';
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
  const health = useHealth(); const sources = useSources(); const keys = useKeys();
  // One window drives both panels: a strip showing an hour beside a table
  // showing a day is the kind of mismatch nobody notices until they act on it.
  const [window, setWindow] = useState<InsightsWindowKey>('24h');
  const insights = useInsights(window);
  const enabled = sources.data?.filter(source => source.enabled);
  const routes = enabled?.reduce((total, source) => total + source.models.length, 0);
  const stats: { label: MessageKey; value: number | undefined; icon: ComponentType<{ size?: number }> }[] = [
    { label: 'activeSources', value: enabled?.length, icon: Network },
    { label: 'availableModels', value: routes, icon: Route },
    { label: 'activeKeys', value: keys.data?.filter(key => key.enabled).length, icon: KeyRound },
    { label: 'recordedRequests', value: health.data?.requests, icon: Radio },
  ];
  const refresh = () => {
    void health.refetch(); void sources.refetch(); void keys.refetch(); void insights.refetch();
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
      <RefreshButton refresh={refresh} busy={health.isFetching || sources.isFetching || keys.isFetching || insights.isFetching} />
    </PageHeading>
    <div className="stats-grid">{stats.map(({ label, value, icon: Icon }) => <div className="stat-card" key={label}><span className="stat-icon"><Icon size={18} /></span><span className="stat-label">{t(label)}</span><strong>{value == null ? '—' : value.toLocaleString()}</strong><span className="sr-only">{value == null ? t('unknown') : ''}</span></div>)}</div>
    {(health.error || sources.error || keys.error) && <ErrorNotice error={health.error || sources.error || keys.error} retry={refresh} />}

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
        <Onboarding
          hasSource={Boolean(sources.data?.some(source => !source.is_demo))}
          hasKey={Boolean(keys.data?.some(key => key.enabled))}
          hasRequest={Boolean(insights.data?.real_successes)}
        />
      </div>
      <div className="stack">
        <HealthPanel query={health} />
        <SourceSummary sources={sources.data ?? []} pending={sources.isPending} error={sources.error}
          onRetry={() => { void sources.refetch(); }} />
      </div>
    </div>
  </div>;
}

/**
 * A short inventory, not a management surface.
 *
 * Adding, editing and testing a source all happen on the sources page; repeating
 * those controls here would make the overview a second place where the same
 * object can be changed. This panel only answers "do I have sources, and are they
 * healthy".
 */
function SourceSummary({ sources, pending, error, onRetry }: {
  sources: { id: string; name: string; enabled: boolean; status: string; is_demo: boolean; models: string[] }[];
  pending: boolean;
  error: unknown;
  onRetry: () => void;
}) {
  const { t } = usePreferences();
  return <section className="panel" data-testid="overview-sources">
    <div className="section-heading">
      <h2>{t('sourceInventory')}</h2>
      <a className="text-link" href="#sources">{t('viewAll')}<ArrowUpRight size={14} /></a>
    </div>
    {error ? <ErrorNotice error={error} retry={onRetry} />
      : pending ? <Loading />
        : !sources.length ? <EmptyState title={t('noSources')} description={t('noSourcesDesc')} />
          : <div className="overview-source-list">{sources.slice(0, 4).map(source => <div className="overview-source" key={source.id}><Network size={17} /><div><strong>{source.name}</strong><span>{t('routeCount', { count: source.models.length })}</span></div><div className="badges">{source.is_demo && <Badge tone="warning">{t('demo')}</Badge>}{(!source.is_demo || source.status !== 'demo' || !source.enabled) && <StatusBadge status={source.enabled ? source.status : 'disabled'} />}</div></div>)}</div>}
  </section>;
}

export interface OnboardingProps { hasSource: boolean; hasKey: boolean; hasRequest: boolean }
function Onboarding({ hasSource, hasKey, hasRequest }: OnboardingProps) {
  const { t } = usePreferences();
  const steps: { title: MessageKey; description: MessageKey; href: string; done: boolean; icon: typeof Network }[] = [
    { title: 'stepSource', description: 'stepSourceDesc', href: '#sources', done: hasSource, icon: Network },
    { title: 'stepTest', description: 'stepTestDesc', href: '#sources', done: hasRequest, icon: Play },
    { title: 'stepKey', description: 'stepKeyDesc', href: '#keys', done: hasKey, icon: KeyRound },
  ];
  return <section className="panel onboarding"><div className="section-heading"><div><h2>{t('getStarted')}</h2><p>{t('setupHint')}</p></div><Badge tone="accent">{steps.filter(step => step.done).length} / 3</Badge></div>
    <div className="setup-steps">{steps.map(({ title, description, href, done, icon: Icon }) => <a key={title} href={href} className="setup-step"><span className="step-icon"><Icon size={17} /></span><div><strong>{t(title)}</strong><p>{t(description)}</p></div>{done ? <CheckCircle2 size={18} className="text-success" aria-label={t('completed')} /> : <Circle size={18} className="text-muted" aria-hidden="true" />}</a>)}</div>
  </section>;
}
