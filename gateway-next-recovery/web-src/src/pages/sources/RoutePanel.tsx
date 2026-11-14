import { useState, type FormEvent } from 'react';
import { useMutation } from '@tanstack/react-query';
import { Route, Trash2 } from 'lucide-react';
import { api } from '../../lib/api';
import { queryClient, queryKeys, useRoutes, useSources } from '../../lib/queries';
import { usePreferences } from '../../components/Preferences';
import { ErrorNotice, Field } from '../../components/UI';
import { formatDate, sanitize } from '../../lib/format';

/** Explicit alias routes: stable names an agent can call, pinned to one
 * (source, model) pair. Ambiguity is never auto-resolved. */
export function RoutePanel() {
  const { t, language } = usePreferences();
  const routes = useRoutes();
  const sources = useSources();
  const [alias, setAlias] = useState('');
  const [sourceId, setSourceId] = useState('');
  const [model, setModel] = useState('');
  const sourcesData = sources.data?.filter(source => !source.is_demo && source.enabled) ?? [];
  const selectedSource = sourcesData.find(source => source.id === sourceId);
  const save = useMutation({
    mutationFn: async () => api.saveRoute({ alias: alias.trim(), source_id: sourceId, model }),
    onSuccess: () => {
      setAlias(''); setSourceId(''); setModel('');
      void queryClient.invalidateQueries({ queryKey: queryKeys.routes });
    },
  });
  const remove = useMutation({
    mutationFn: async (routeAlias: string) => api.deleteRoute(routeAlias),
    onSuccess: () => void queryClient.invalidateQueries({ queryKey: queryKeys.routes }),
  });
  function submit(event: FormEvent) {
    event.preventDefault();
    if (alias.trim() && sourceId && model && !save.isPending) save.mutate();
  }
  return <section className="panel" data-testid="route-panel">
    <h2><Route size={18} />{t('routesTitle')}</h2>
    <p className="hint">{t('routesHint')}</p>
    {routes.data?.length ? <div className="key-list">{routes.data.map(route => {
      const source = sources.data?.find(s => s.id === route.source_id);
      return <div className="key-row" data-testid={`route-${route.alias}`} key={route.alias}>
        <div><strong className="mono">{sanitize(route.alias)}</strong><span className="hint block">
          {t('routesTarget', { source: source?.name ?? sanitize(route.source_id), model: sanitize(route.model) })}
          {route.last_used_at ? ` · ${t('routesLastUsed', { time: formatDate(route.last_used_at, language, t('unknown')) })}` : ''}
        </span></div>
        <div className="actions">
          <button className="icon-button button-danger" aria-label={`${t('delete')} ${route.alias}`} onClick={() => { if (window.confirm(t('routeDeleteConfirm', { alias: route.alias }))) remove.mutate(route.alias); }} disabled={remove.isPending}><Trash2 size={16} /></button>
        </div>
      </div>;
    })}</div> : <p className="hint">{t('noRoutes')}</p>}
    <form className="key-create-form" onSubmit={submit}>
      <Field label={t('routeAlias')} hint={t('routeAliasHint')}>
        <input data-testid="route-alias" value={alias} onChange={event => setAlias(event.target.value)} placeholder={t('routeAliasPlaceholder')} required maxLength={256} disabled={save.isPending || !sourcesData.length} />
      </Field>
      <Field label={t('routeSource')}>
        <select data-testid="route-source" value={sourceId} onChange={event => { setSourceId(event.target.value); setModel(''); }} disabled={save.isPending || !sourcesData.length} required>
          <option value="">{t('subscriptionLinkNone')}</option>
          {sourcesData.map(source => <option key={source.id} value={source.id}>{source.name}</option>)}
        </select>
      </Field>
      <Field label={t('routeModel')}>
        <select data-testid="route-model" value={model} onChange={event => setModel(event.target.value)} disabled={!selectedSource || save.isPending} required>
          <option value="">{t('subscriptionLinkNone')}</option>
          {(selectedSource?.models ?? []).map(model => <option key={model} value={model}>{model}</option>)}
        </select>
      </Field>
      <button className="button button-small" data-testid="route-save" disabled={!alias.trim() || !sourceId || !model || save.isPending}>{t('routeSave')}</button>
    </form>
    {save.error && <ErrorNotice error={save.error} />}
    {remove.error && <ErrorNotice error={remove.error} />}
    {routes.error && <ErrorNotice error={routes.error} retry={() => { void routes.refetch(); }} />}
  </section>;
}
