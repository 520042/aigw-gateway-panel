import { useMemo, useState } from 'react';
import { Boxes, Layers, Plus, Trash2 } from 'lucide-react';
import { useMutation } from '@tanstack/react-query';
import { api } from '../../lib/api';
import { queryClient, queryKeys, useGroups, usePlugins, useSources } from '../../lib/queries';
import { usePreferences } from '../../components/Preferences';
import { Badge, EmptyState, ErrorNotice, Loading, StatusBadge } from '../../components/UI';
import { Collapse } from '../../components/Collapse';
import { sanitize } from '../../lib/format';
import { pluginText } from '../../lib/pluginFields';
import type { Plugin, RouteGroup, Source } from '../../lib/types';

/**
 * One source's models, with the protocol information that used to live on its own
 * page.
 *
 * The separate "protocol implementations" page listed adapters as a catalogue of
 * 39 cards, which answered "which adapters exist" — a question nobody has while
 * operating a gateway. The question people do have is "which adapter is this
 * source using, and what does it do", so the adapter facts moved here, next to the
 * models they serve.
 */
function SourceModels({ source, plugin, groups, onAssign }: {
  source: Source;
  plugin: Plugin | undefined;
  groups: RouteGroup[];
  onAssign: (sourceId: string, model: string) => void;
}) {
  const { t, language } = usePreferences();
  const [open, setOpen] = useState(false);
  const profile = plugin?.protocol_profile;
  const capabilities = plugin
    ? ([
      [t('pluginChat'), plugin.chat],
      [t('pluginStreaming'), plugin.streaming],
      [t('pluginToolCalling'), plugin.tool_calling],
    ] as const).filter(([, on]) => on).map(([label]) => label)
    : [];
  // Which group each model already belongs to, and where in that group.
  const membership = useMemo(() => {
    const map = new Map<string, { group: string; position: number }>();
    for (const group of groups) {
      group.members.forEach((member, index) => {
        if (member.source_id !== source.id) return;
        // First membership wins: a model can technically appear in several groups,
        // and showing the first is more useful than hiding that it is in any.
        if (!map.has(member.model)) map.set(member.model, { group: group.name, position: index + 1 });
      });
    }
    return map;
  }, [groups, source.id]);

  return <section className="panel" data-testid={`models-source-${source.id}`}>
    <div className="section-heading">
      <button type="button" className="category-toggle" aria-expanded={open} onClick={() => setOpen(value => !value)}
        data-testid={`models-toggle-${source.id}`}>
        <span className={open ? 'category-chevron open' : 'category-chevron'} aria-hidden="true">▸</span>
        <h2>{sanitize(source.name)}</h2>
        <Badge tone="neutral">{t('modelCount', { count: source.models.length })}</Badge>
        {plugin && <Badge tone="neutral">{sanitize(plugin.id)}</Badge>}
        <StatusBadge status={source.enabled ? source.status : 'disabled'} />
      </button>
    </div>
    <Collapse open={open} testId={`models-body-${source.id}`}>
      {/* Adapter facts, on demand: paths, credential placement and capabilities are
          diagnostic when a call fails, and noise the rest of the time. */}
      {plugin && <div className="models-adapter" data-testid={`adapter-facts-${source.id}`}>
        <dl>
          <div><dt>{t('adapterLabel')}</dt><dd><code>{sanitize(plugin.id)}</code></dd></div>
          {profile?.chat_path && <div><dt>{t('pluginChatPath')}</dt><dd><code>{sanitize(profile.chat_path)}</code></dd></div>}
          {profile?.models_path && <div><dt>{t('pluginModelsPath')}</dt><dd><code>{sanitize(profile.models_path)}</code></dd></div>}
          <div><dt>{t('pluginCredentialPlacement')}</dt><dd><code>{sanitize(profile?.auth_placement ?? 'none')}</code></dd></div>
          {capabilities.length > 0 && <div><dt>{t('pluginCapabilities')}</dt><dd>{capabilities.join(' · ')}</dd></div>}
        </dl>
        <p className="hint">{t(plugin.runnable ? 'adapterRunnable' : 'adapterNotRunnable')}</p>
        {plugin.unavailable_reason && <p className="notice notice-warning">{sanitize(plugin.unavailable_reason)}</p>}
      </div>}
      <div className="model-list" aria-label={t('models')}>
        {source.models.length
          ? source.models.map(model => {
            const where = membership.get(model);
            return <div className="model-row" key={model} data-testid={`model-${source.id}-${model}`}>
              <code>{sanitize(model)}</code>
              <div className="model-row-actions">
                {where
                  ? <Badge tone="accent">{t('modelInGroup', { group: where.group, position: where.position })}</Badge>
                  : <span className="hint">{t('modelUnassigned')}</span>}
                <button type="button" className="button button-small" data-testid={`assign-${source.id}-${model}`}
                  onClick={() => onAssign(source.id, model)}>{t('modelAssign')}</button>
              </div>
            </div>;
          })
          : <p className="hint">{t('noModels')}</p>}
      </div>
      <p className="hint">{pluginText(plugin?.name_i18n, language, source.plugin_id)}</p>
    </Collapse>
  </section>;
}

/**
 * Route groups: a name clients call, backed by ordered targets.
 *
 * Explicitly not the same thing as an alias. An alias is pinned to one
 * destination; a group is a set of candidates the gateway picks from. The page
 * says so, because the difference decides whether a client sees stable or
 * varying behaviour behind one name.
 */
function GroupPanel({ groups, sources, onChanged }: {
  groups: RouteGroup[];
  sources: Source[];
  onChanged: () => void;
}) {
  const { t } = usePreferences();
  const [draft, setDraft] = useState<{ group: string; source: string; model: string } | null>(null);
  const save = useMutation({
    mutationFn: async (input: { group: RouteGroup; members: RouteGroup['members'] }) =>
      api.saveGroup({ name: input.group.name, description: input.group.description, members: input.members }),
    onSuccess: () => { setDraft(null); onChanged(); },
  });
  const remove = useMutation({
    mutationFn: async (name: string) => api.deleteGroup(name),
    onSuccess: () => { setDraft(null); onChanged(); },
  });

  const nameOf = (id: string) => sources.find(source => source.id === id)?.name ?? sanitize(id);
  const draftSource = sources.find(source => source.id === draft?.source);

  return <section className="panel" data-testid="group-panel">
    <div className="section-heading">
      <div>
        <h2><Layers size={18} />{t('groupsTitle')}</h2>
        <p className="hint">{t('groupsHint')}</p>
      </div>
    </div>
    {!groups.length
      ? <EmptyState title={t('groupsEmpty')} description={t('groupsEmptyDesc')} />
      : <div className="stack">{groups.map(group => <div className="group-row" key={group.name} data-testid={`group-${group.name}`}>
        <div className="group-head">
          <strong className="mono">{sanitize(group.name)}</strong>
          <Badge tone={group.members.length ? 'accent' : 'warning'}>
            {t('groupMemberCount', { count: group.members.length })}
          </Badge>
          {!group.members.length && <span className="hint">{t('groupEmptyWarning')}</span>}
        </div>
        {group.members.length > 0 && <ol className="group-members">
          {group.members.map((member, index) => <li key={`${member.source_id}-${member.model}`} data-testid={`group-${group.name}-member-${index}`}>
            <span className="group-position">{index + 1}</span>
            <span className="mono">{sanitize(member.model)}</span>
            <span className="hint">· {sanitize(nameOf(member.source_id))}</span>
            <button type="button" className="icon-button button-danger" aria-label={t('groupRemoveMember')}
              data-testid={`group-${group.name}-remove-${index}`}
              disabled={save.isPending}
              onClick={() => save.mutate({ group, members: group.members.filter((_, at) => at !== index) })}>
              <Trash2 size={13} />
            </button>
          </li>)}
        </ol>}
        {/* Adding is per group, and the source is picked first: a model name alone
            is ambiguous the moment two sources serve the same one. */}
        <div className="group-add">
          <select aria-label={t('groupPickSource')} value={draft?.group === group.name ? draft.source : ''}
            onChange={event => setDraft({ group: group.name, source: event.target.value, model: '' })}>
            <option value="">{t('groupPickSource')}</option>
            {sources.filter(source => !source.is_demo && source.enabled).map(source =>
              <option key={source.id} value={source.id}>{source.name}</option>)}
          </select>
          <select aria-label={t('groupPickModel')} value={draft?.group === group.name ? draft.model : ''}
            disabled={!draft || draft.group !== group.name || !draftSource}
            onChange={event => setDraft(current => current ? { ...current, model: event.target.value } : current)}>
            <option value="">{t('groupPickModel')}</option>
            {(draftSource?.models ?? []).map(model => <option key={model} value={model}>{model}</option>)}
          </select>
          <button type="button" className="button button-small" data-testid={`group-${group.name}-add`}
            disabled={save.isPending || !draft || draft.group !== group.name || !draft.source || !draft.model}
            onClick={() => {
              if (!draft) return;
              save.mutate({ group, members: [...group.members, { source_id: draft.source, model: draft.model }] });
            }}><Plus size={13} />{t('groupAddMember')}</button>
        </div>
      </div>)}</div>}
    {save.error && <ErrorNotice error={save.error} />}
    {remove.error && <ErrorNotice error={remove.error} />}
  </section>;
}

/**
 * 「模型与分组」as a page body, reusable inside the credentials page shell.
 *
 * The page used to be "Credentials", whose only job was refreshing and deleting
 * accounts — a page that said "this page only manages existing credentials" in its
 * own empty state. Models and the groups they belong to are what an operator
 * actually opens a gateway console to change.
 */
export function ModelsAndGroups() {
  const { t } = usePreferences();
  const groups = useGroups();
  const sources = useSources();
  const plugins = usePlugins();
  const assign = useMutation({
    mutationFn: async (input: { group: RouteGroup; sourceId: string; model: string }) =>
      api.saveGroup({
        name: input.group.name,
        description: input.group.description,
        // Appended: the existing order is the operator's, and a new member is
        // tried last unless they reorder it.
        members: [...input.group.members, { source_id: input.sourceId, model: input.model }],
      }),
    onSuccess: () => void queryClient.invalidateQueries({ queryKey: queryKeys.groups }),
  });
  const refresh = () => { void groups.refetch(); void sources.refetch(); };

  const pluginById = useMemo(() => {
    const map = new Map<string, Plugin>();
    for (const plugin of plugins.data?.plugins ?? []) map.set(plugin.id, plugin);
    return map;
  }, [plugins.data]);
  const realSources = (sources.data ?? []).filter(source => !source.is_demo);
  // Assigning needs a target group. Defaulting to the first keeps the common case
  // (one group named auto) a single click.
  const assignTarget = groups.data?.[0];

  return <div className="stack">
    {groups.error && <ErrorNotice error={groups.error} retry={() => { void groups.refetch(); }} />}
    {sources.error && <ErrorNotice error={sources.error} retry={() => { void sources.refetch(); }} />}
    {groups.isPending || sources.isPending ? <Loading /> : <>
      <GroupPanel groups={groups.data ?? []} sources={realSources} onChanged={refresh} />
      <div className="section-heading">
        <div><h2><Boxes size={18} />{t('sourceModelsTitle')}</h2><p className="hint">{t('sourceModelsHint')}</p></div>
      </div>
      {!realSources.length
        ? <section className="panel"><EmptyState title={t('noSources')} description={t('noSourcesDesc')} /></section>
        : realSources.map(source => <SourceModels
          key={source.id}
          source={source}
          plugin={pluginById.get(source.plugin_id)}
          groups={groups.data ?? []}
          onAssign={(sourceId, model) => {
            if (!assignTarget) return;
            assign.mutate({ group: assignTarget, sourceId, model });
          }}
        />)}
      {assign.error && <ErrorNotice error={assign.error} />}
      {assign.isPending && <p role="status" className="hint">{t('working')}</p>}
    </>}
  </div>;
}
