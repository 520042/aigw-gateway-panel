import { ArrowUpRight, CheckCircle2, Circle, KeyRound, Network, Play, Radio, Route } from 'lucide-react';
import type { ComponentType } from 'react';
import { useHealth, useKeys, useRequests, useSources } from '../lib/queries';
import { usePreferences } from '../components/Preferences';
import { Badge, EmptyState, ErrorNotice, Loading, PageHeading, RefreshButton, StatusBadge } from '../components/UI';
import { ActivityTable } from './activity/ActivityTable';
import { HealthPanel } from './overview/HealthPanel';
import type { MessageKey } from '../i18n';

export function OverviewPage() {
  const { t } = usePreferences();
  const health = useHealth(); const sources = useSources(); const keys = useKeys(); const requests = useRequests();
  const enabled = sources.data?.filter(source => source.enabled);
  const routes = enabled?.reduce((total, source) => total + source.models.length, 0);
  const stats: { label: MessageKey; value: number | undefined; icon: ComponentType<{ size?: number }> }[] = [
    { label: 'activeSources', value: enabled?.length, icon: Network },
    { label: 'availableModels', value: routes, icon: Route },
    { label: 'activeKeys', value: keys.data?.filter(key => key.enabled).length, icon: KeyRound },
    { label: 'recordedRequests', value: health.data?.requests, icon: Radio },
  ];
  const refresh = () => { void health.refetch(); void sources.refetch(); void keys.refetch(); void requests.refetch(); };
  return <div className="page stack"><section className="brand-banner"><div><p className="brand-kicker mono">{t('overviewKicker')}</p><h1>{t('overviewBrandTitle')}</h1><p>{t('overviewBrandDesc')}</p></div><div className="brand-orbit" aria-hidden="true"><span /><i /><b /></div></section><PageHeading title={t('overview')} description={t('overviewDesc')}><RefreshButton refresh={refresh} busy={health.isFetching || sources.isFetching || keys.isFetching || requests.isFetching} /></PageHeading>
    <div className="stats-grid">{stats.map(({ label, value, icon: Icon }) => <div className="stat-card" key={label}><span className="stat-icon"><Icon size={18} /></span><span className="stat-label">{t(label)}</span><strong>{value == null ? '—' : value.toLocaleString()}</strong><span className="sr-only">{value == null ? t('unknown') : ''}</span></div>)}</div>
    {(health.error || sources.error || keys.error) && <ErrorNotice error={health.error || sources.error || keys.error} retry={refresh} />}
    <div className="overview-grid"><div className="stack"><Onboarding hasSource={Boolean(sources.data?.some(source => !source.is_demo))} hasKey={Boolean(keys.data?.some(key => key.enabled))} hasRequest={Boolean(requests.data?.some(request => request.status === 'success' && sources.data?.some(source => source.id === request.source_id && !source.is_demo)))} />
      <section className="panel"><div className="section-heading"><h2>{t('sourceInventory')}</h2><a className="text-link" href="#sources">{t('viewAll')}<ArrowUpRight size={14} /></a></div>
        {sources.isPending ? <Loading /> : !sources.data?.length ? <EmptyState title={t('noSources')} description={t('noSourcesDesc')} /> : <div className="overview-source-list">{sources.data.slice(0, 4).map(source => <div className="overview-source" key={source.id}><Network size={17} /><div><strong>{source.name}</strong><span>{t('routeCount', { count: source.models.length })}</span></div><div className="badges">{source.is_demo && <Badge tone="warning">{t('demo')}</Badge>}{(!source.is_demo || source.status !== 'demo' || !source.enabled) && <StatusBadge status={source.enabled ? source.status : 'disabled'} />}</div></div>)}</div>}
      </section></div><HealthPanel query={health} /></div>
    <section className="panel"><div className="section-heading"><h2>{t('recentActivity')}</h2><a className="text-link" href="#activity">{t('viewAll')}<ArrowUpRight size={14} /></a></div>
      {requests.error && <ErrorNotice error={requests.error} retry={() => { void requests.refetch(); }} />}
      {requests.isPending ? <Loading /> : requests.data?.length ? <ActivityTable records={requests.data.slice(0, 5)} sources={sources.data ?? []} compact /> : <EmptyState title={t('noActivity')} description={t('noActivityDesc')} />}
    </section>
  </div>;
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
