import { useState, type FormEvent } from 'react';
import { useMutation } from '@tanstack/react-query';
import { ArrowDown, ArrowUp, Plus, Route, Trash2 } from 'lucide-react';
import { api } from '../../lib/api';
import { queryClient, queryKeys, useRoutes, useSources } from '../../lib/queries';
import { usePreferences } from '../../components/Preferences';
import { ErrorNotice, Field } from '../../components/UI';
import { Collapse } from '../../components/Collapse';
import { formatDate, sanitize } from '../../lib/format';
import type { ModelRoute, ModelRouteTarget } from '../../lib/types';

/** Explicit alias routes: stable names an agent can call, pinned to one
 * (source, model) pair — or to an ordered chain of them. Ambiguity is never
 * auto-resolved, and a chain only advances when a target is unavailable. */
export function RoutePanel() {
  const { t } = usePreferences();
  const routes = useRoutes();
  const sources = useSources();
  // Folded by default for the same reason as the grant panel: an alias is set up
  // once, while the source list is read on every visit.
  const [open, setOpen] = useState(false);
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
    <div className="section-heading">
      <button type="button" className="category-toggle" aria-expanded={open} onClick={() => setOpen(value => !value)} data-testid="route-toggle">
        <span className={open ? 'category-chevron open' : 'category-chevron'} aria-hidden="true">▸</span>
        <h2><Route size={18} />{t('routesTitle')}</h2>
        {!open && <span className="hint">{t('grantPanelFolded')}</span>}
      </button>
    </div>
    <Collapse open={open} testId="route-body">
    <p className="hint">{t('routesHint')}</p>
    {routes.data?.length ? <div className="key-list">{routes.data.map(route =>
      <RouteRow
        key={route.alias}
        route={route}
        sources={sourcesData}
        removing={remove.isPending}
        onRemove={() => { if (window.confirm(t('routeDeleteConfirm', { alias: route.alias }))) remove.mutate(route.alias); }}
      />,
    )}</div> : <p className="hint">{t('noRoutes')}</p>}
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
    </Collapse>
  </section>;
}

/** One alias, with its chain editable in place.
 *
 * The chain is edited as a whole because the backend replaces it as a whole: a
 * per-target call would have to send the rest of the list anyway. */
function RouteRow({ route, sources, removing, onRemove }: {
  route: ModelRoute;
  sources: { id: string; name: string; models: string[] }[];
  removing: boolean;
  onRemove: () => void;
}) {
  const { t, language } = usePreferences();
  // Local copy while editing so a reorder does not have to round-trip before it
  // is visible. `null` means "not editing": the row then shows the saved chain.
  const [draft, setDraft] = useState<ModelRouteTarget[] | null>(null);
  const [addedSource, setAddedSource] = useState('');
  const [addedModel, setAddedModel] = useState('');
  const chain = draft ?? route.targets;
  const saving = useMutation({
    mutationFn: async (targets: ModelRouteTarget[]) => api.saveRouteChain({ alias: route.alias, targets }),
    onSuccess: () => {
      setDraft(null); setAddedSource(''); setAddedModel('');
      void queryClient.invalidateQueries({ queryKey: queryKeys.routes });
    },
  });
  const dirty = draft !== null;
  const nameOf = (id: string) => sources.find(source => source.id === id)?.name ?? sanitize(id);
  const addSource = sources.find(source => source.id === addedSource);
  const duplicate = chain.some(target => target.source_id === addedSource && target.model === addedModel);
  function edit(next: ModelRouteTarget[]) { setDraft(next); }
  function move(index: number, delta: number) {
    const next = [...chain];
    const [moved] = next.splice(index, 1);
    next.splice(index + delta, 0, moved);
    edit(next);
  }
  return <div className="key-row route-row" data-testid={`route-${route.alias}`}>
    <div className="route-body">
      <strong className="mono">{sanitize(route.alias)}</strong>
      <span className="hint block">
        {route.last_used_at ? t('routesLastUsed', { time: formatDate(route.last_used_at, language, t('unknown')) }) : ''}
      </span>
      <ol className="route-chain" data-testid={`route-chain-${route.alias}`}>
        {chain.map((target, index) => <li className="route-target" key={`${target.source_id}/${target.model}`}>
          <span className="route-target-label">
            <span className="route-target-index">{index === 0 ? t('routePrimary') : index + 1}</span>
            {t('routesTarget', { source: nameOf(target.source_id), model: sanitize(target.model) })}
          </span>
          {dirty && <span className="actions">
            <button className="icon-button" aria-label={t('routeMoveUp')} disabled={index === 0} onClick={() => move(index, -1)}><ArrowUp size={14} /></button>
            <button className="icon-button" aria-label={t('routeMoveDown')} disabled={index === chain.length - 1} onClick={() => move(index, 1)}><ArrowDown size={14} /></button>
            <button className="icon-button button-danger" aria-label={t('routeRemoveFallback')} onClick={() => edit(chain.filter((_, i) => i !== index))}><Trash2 size={14} /></button>
          </span>}
        </li>)}
      </ol>
      {chain.length === 1 && <p className="hint">{t('routeChainEmpty')}</p>}
      {dirty && <div className="route-chain-editor">
        <p className="hint">{t('routeFallbackHint')}</p>
        <div className="route-chain-add">
          <select aria-label={t('routeSource')} value={addedSource} onChange={event => { setAddedSource(event.target.value); setAddedModel(''); }}>
            <option value="">{t('subscriptionLinkNone')}</option>
            {sources.map(source => <option key={source.id} value={source.id}>{source.name}</option>)}
          </select>
          <select aria-label={t('routeModel')} value={addedModel} onChange={event => setAddedModel(event.target.value)} disabled={!addSource}>
            <option value="">{t('subscriptionLinkNone')}</option>
            {(addSource?.models ?? []).map(model => <option key={model} value={model}>{model}</option>)}
          </select>
          <button
            className="button button-small"
            data-testid={`route-add-${route.alias}`}
            disabled={!addedSource || !addedModel || duplicate || chain.length >= 8}
            onClick={() => { edit([...chain, { source_id: addedSource, model: addedModel }]); setAddedSource(''); setAddedModel(''); }}
          ><Plus size={14} />{t('routeAddFallback')}</button>
        </div>
        <div className="actions">
          <button className="button button-small" data-testid={`route-chain-save-${route.alias}`} disabled={saving.isPending || !chain.length} onClick={() => saving.mutate(chain)}>{t('routeChainSave')}</button>
          <button className="button button-small" disabled={saving.isPending} onClick={() => { setDraft(null); setAddedSource(''); setAddedModel(''); }}>{t('cancel')}</button>
        </div>
      </div>}
      {saving.error && <ErrorNotice error={saving.error} />}
    </div>
    <div className="actions">
      {!dirty && <button className="button button-small" data-testid={`route-edit-${route.alias}`} onClick={() => setDraft(route.targets)}>{t('edit')}</button>}
      <button className="icon-button button-danger" aria-label={`${t('delete')} ${route.alias}`} onClick={onRemove} disabled={removing}><Trash2 size={16} /></button>
    </div>
  </div>;
}
