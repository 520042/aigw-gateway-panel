import { useState } from 'react';
import { useMutation, useQuery } from '@tanstack/react-query';
import { ArrowDown, ArrowUp, GitBranch, Plus, Trash2 } from 'lucide-react';
import { api } from '../../lib/api';
import { queryClient, queryKeys, useProviderConnections } from '../../lib/queries';
import { usePreferences } from '../../components/Preferences';
import { useConfirm } from '../../components/Confirm';
import { Badge, EmptyState, ErrorNotice, Loading } from '../../components/UI';
import { Collapse } from '../../components/Collapse';
import { sanitize } from '../../lib/format';
import type { ModelRoute, ModelRouteTarget, ProviderConnection } from '../../lib/types';

/** The chain ceiling the gateway enforces. The editor refuses a longer one
 *  rather than letting the save fail with a generic 400. */
const MAX_TARGETS = 8;

function RouteRow({ route, connections, saving, onSave, onDelete }: {
  route: ModelRoute;
  connections: ProviderConnection[];
  saving: boolean;
  onSave: (targets: ModelRouteTarget[]) => void;
  onDelete: () => void;
}) {
  const { t } = usePreferences();
  const [open, setOpen] = useState(route.targets.length > 1);
  const [connectionId, setConnectionId] = useState('');
  const [model, setModel] = useState('');
  const selected = connections.find(connection => connection.id === connectionId);
  const models = useQuery({
    queryKey: ['connection-models', connectionId],
    queryFn: () => api.providerConnectionModels(connectionId),
    enabled: !!connectionId && !!selected?.capabilities.includes('models'),
    retry: false,
  });
  const nameOf = (id: string) => connections.find(connection => connection.id === id)?.display_name ?? sanitize(id);
  return <div className="route-row" data-testid={`route-${route.alias}`}>
    <div className="route-body">
      <button type="button" className="group-head" aria-expanded={open} onClick={() => setOpen(value => !value)}>
        <span className={open ? 'category-chevron open' : 'category-chevron'} aria-hidden="true">▸</span>
        <strong className="mono">{sanitize(route.alias)}</strong>
        <Badge tone="accent">{t('groupMemberCount', { count: route.targets.length })}</Badge>
      </button>
      <Collapse open={open} testId={`route-body-${route.alias}`}>
        <ol className="route-chain">{route.targets.map((target, index) => {
          const move = (to: number) => {
            if (to < 0 || to >= route.targets.length) return;
            const next = [...route.targets];
            const [moved] = next.splice(index, 1);
            next.splice(to, 0, moved);
            onSave(next);
          };
          return <li className="route-target" key={`${target.source_id}-${target.model}`}>
            <span className="route-target-label">
              <span className="route-target-index">
                {index === 0 ? t('routePrimary') : t('routeFallback')}
              </span>
              <span className="mono">{sanitize(target.model)}</span>
              <span className="hint">· {nameOf(target.source_id)}</span>
            </span>
            <span className="actions">
              <button type="button" className="icon-button" aria-label={t('routeMoveUp')} disabled={saving || index === 0} onClick={() => move(index - 1)}><ArrowUp size={13} /></button>
              <button type="button" className="icon-button" aria-label={t('routeMoveDown')} disabled={saving || index === route.targets.length - 1} onClick={() => move(index + 1)}><ArrowDown size={13} /></button>
              <button type="button" className="icon-button button-danger" aria-label={t('routeRemoveFallback')}
                disabled={saving || route.targets.length === 1}
                onClick={() => onSave(route.targets.filter((_, at) => at !== index))}><Trash2 size={13} /></button>
            </span>
          </li>;
        })}</ol>
        <p className="hint">{t('routeFallbackHint')}</p>
        <div className="route-chain-add">
          <select aria-label={t('groupPickSource')} value={connectionId} onChange={event => { setConnectionId(event.target.value); setModel(''); }}>
            <option value="">{t('groupPickSource')}</option>
            {connections.filter(connection => connection.enabled).map(connection =>
              <option key={connection.id} value={connection.id}>{connection.display_name}</option>)}
          </select>
          <select aria-label={t('groupPickModel')} value={model} disabled={!selected} onChange={event => setModel(event.target.value)}>
            <option value="">{t('groupPickModel')}</option>
            {(models.data ?? []).map(entry => <option key={entry.model} value={entry.model}>{entry.model}</option>)}
          </select>
          <button type="button" className="button button-small" disabled={saving || !connectionId || !model || route.targets.length >= MAX_TARGETS}
            onClick={() => { onSave([...route.targets, { source_id: connectionId, model }]); setModel(''); }}>
            <Plus size={13} />{t('routeAddFallback')}
          </button>
        </div>
        <div className="group-actions">
          <button type="button" className="button button-small button-danger" disabled={saving} onClick={onDelete}>
            <Trash2 size={13} />{t('routeDelete')}
          </button>
        </div>
      </Collapse>
    </div>
  </div>;
}

/**
 * Stable aliases and their fallback chains.
 *
 * Restores the editor G6 removed with the old models page. The backend and the
 * contract have carried `targets` all along; without this panel an operator could
 * only create a single-target alias by hand-writing a request, and could not see
 * the chain a request would actually walk.
 */
export function RouteAliases() {
  const { t } = usePreferences();
  const { ask, dialog } = useConfirm();
  const connections = useProviderConnections();
  const routes = useQuery({ queryKey: queryKeys.routes, queryFn: ({ signal }) => api.routes(signal), retry: false });
  const [alias, setAlias] = useState('');
  const [connectionId, setConnectionId] = useState('');
  const [model, setModel] = useState('');
  const selected = connections.data?.find(connection => connection.id === connectionId);
  const models = useQuery({
    queryKey: ['connection-models', connectionId],
    queryFn: () => api.providerConnectionModels(connectionId),
    enabled: !!connectionId && !!selected?.capabilities.includes('models'),
    retry: false,
  });
  const invalidate = () => { void queryClient.invalidateQueries({ queryKey: queryKeys.routes }); };
  const create = useMutation({
    mutationFn: () => api.saveRouteChain({ alias: alias.trim(), targets: [{ source_id: connectionId, model }] }),
    onSuccess: () => { setAlias(''); setModel(''); invalidate(); },
  });
  const save = useMutation({
    mutationFn: (input: { alias: string; targets: ModelRouteTarget[] }) => api.saveRouteChain(input),
    onSuccess: invalidate,
  });
  const remove = useMutation({
    mutationFn: (name: string) => api.deleteRoute(name),
    onSuccess: invalidate,
  });
  const list = routes.data ?? [];
  const canCreate = !!alias.trim() && !alias.includes('@') && !!connectionId && !!model;
  return <section className="panel" data-testid="route-panel">
    <div className="section-heading">
      <div><h2><GitBranch size={18} />{t('routesTitle')}</h2><p className="hint">{t('routesHint')}</p></div>
    </div>
    <form className="group-create" onSubmit={event => { event.preventDefault(); if (canCreate) create.mutate(); }}>
      <input aria-label={t('routeAlias')} placeholder={t('routeAliasPlaceholder')} value={alias}
        maxLength={256} onChange={event => setAlias(event.target.value)} data-testid="route-alias-input" />
      <select aria-label={t('groupPickSource')} value={connectionId} onChange={event => { setConnectionId(event.target.value); setModel(''); }}>
        <option value="">{t('groupPickSource')}</option>
        {(connections.data ?? []).filter(connection => connection.enabled).map(connection =>
          <option key={connection.id} value={connection.id}>{connection.display_name}</option>)}
      </select>
      <select aria-label={t('groupPickModel')} value={model} disabled={!selected} onChange={event => setModel(event.target.value)}>
        <option value="">{t('groupPickModel')}</option>
        {(models.data ?? []).map(entry => <option key={entry.model} value={entry.model}>{entry.model}</option>)}
      </select>
      <button type="submit" className="button button-small" disabled={!canCreate || create.isPending} data-testid="route-create">
        <Plus size={13} />{t('routeSave')}
      </button>
    </form>
    {create.error && <ErrorNotice error={create.error} />}
    {routes.isPending ? <Loading /> : !list.length
      ? <EmptyState title={t('noRoutes')} description={undefined} />
      : <div className="stack">{list.map(route => <RouteRow key={route.alias} route={route}
        connections={connections.data ?? []}
        saving={save.isPending || remove.isPending}
        onSave={targets => save.mutate({ alias: route.alias, targets })}
        onDelete={() => {
          void ask(t('routeDeleteConfirm', { alias: route.alias })).then(ok => { if (ok) remove.mutate(route.alias); });
        }} />)}</div>}
    {save.error && <ErrorNotice error={save.error} />}
    {remove.error && <ErrorNotice error={remove.error} />}
    {dialog}
  </section>;
}
