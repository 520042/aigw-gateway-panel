import { useEffect, useMemo, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Layers, Plus, Search, Sparkles, Trash2 } from 'lucide-react';
import { api } from '../../lib/api';
import { queryKeys, useGroups, useProviderConnections } from '../../lib/queries';
import { usePreferences } from '../../components/Preferences';
import { useConfirm, usePrompt } from '../../components/Confirm';
import { EmptyState, ErrorNotice, Loading } from '../../components/UI';
import { Drawer } from '../../components/Drawer';
import { sanitize } from '../../lib/format';
import type { FoundGroup, FoundGroupMember, RouteGroup } from '../../lib/types';
import { GroupRow, NewGroupRow, FoundGroupRow, type GroupDraft } from './GroupRow';
import { ModelCatalogue } from './ModelCatalogue';
import { buildTemplates } from './templates';
import { PluginPageEmbedded } from '../plugins/PluginPage';

function automatic(group: RouteGroup): boolean {
  return group.name === 'free';
}

/**
 * Models and their routing groups.
 *
 * Two surfaces, not three: the routing groups (where an operator makes a name
 * out of several models) and the read-only catalogue of what each connection
 * serves. The global alias editor and a third copy of the connection list are
 * removed from this page — a group already is the stable name, and per-key
 * aliases belong to access keys.
 */
export function ConnectionModelsAndGroups() {
  const { t } = usePreferences();
  const client = useQueryClient();
  const { ask, dialog } = useConfirm();
  const prompt = usePrompt();
  const connections = useProviderConnections();
  const groups = useGroups();
  const catalogue = useQuery({
    queryKey: ['model-catalogue'],
    queryFn: ({ signal }) => api.modelCatalogue(signal),
    retry: false,
    staleTime: 30_000,
  });
  const [tab, setTab] = useState<'groups' | 'models'>('groups');
  const [search, setSearch] = useState('');
  const [showAllFound, setShowAllFound] = useState(false);
  const [templatesOpen, setTemplatesOpen] = useState(false);
  const [draft, setDraft] = useState<GroupDraft | null>(null);
  // A template or "adopt" creates the draft in the "My groups" section far
  // below the 80 automatic groups. Without moving the viewport the click looks
  // like it did nothing: the template shelf closes and the page stays put.
  // Scroll the new draft into view whenever one is opened.
  useEffect(() => {
    if (!draft) return;
    // Scroll synchronously after commit: requestAnimationFrame is paused for a
    // background/occluded tab, where the draft would open off-screen with no
    // other sign that the template click worked.
    const target = typeof document !== 'undefined' ? document.querySelector('[data-testid="group-draft"]') : null;
    const element = target as HTMLElement | null;
    if (element && typeof element.scrollIntoView === 'function') {
      element.scrollIntoView({ block: 'center' });
    }
  }, [draft]);
  const [notice, setNotice] = useState<string | null>(null);
  const found = useQuery({
    queryKey: ['groups-found'],
    queryFn: ({ signal }) => api.foundGroups(signal),
    retry: false,
    staleTime: 30_000,
  });
  const foundToggle = useMutation({
    mutationFn: (on: boolean) => api.setFoundGroups(on),
    onSuccess: data => {
      setNotice(t(data.on ? 'foundGroupsOn' : 'foundGroupsOff'));
      void client.invalidateQueries({ queryKey: ['groups-found'] });
      void client.invalidateQueries({ queryKey: ['model-catalogue'] });
    },
  });
  const foundSwitch = useMutation({
    mutationFn: (input: { name: string; on: boolean }) => api.switchFoundGroup(input.name, input.on),
    // The response is the whole found-groups document, whose `on` is the master
    // switch; using it here said "re-enabled" for a group just switched off.
    onSuccess: (_data, input) => {
      setNotice(t(input.on ? 'foundGroupOn' : 'foundGroupOff'));
      void client.invalidateQueries({ queryKey: ['groups-found'] });
      void client.invalidateQueries({ queryKey: ['model-catalogue'] });
    },
  });
  const skipProvider = useMutation({
    mutationFn: (input: { id: string; skip: boolean }) => {
      const current = new Set(found.data?.skip ?? []);
      if (input.skip) current.add(input.id);
      else current.delete(input.id);
      return api.setFoundGroups(!!found.data?.on, [...current]);
    },
    onSuccess: data => {
      setNotice(t('foundSkipSaved', { count: data.skip?.length ?? 0 }));
      void client.invalidateQueries({ queryKey: ['groups-found'] });
      void client.invalidateQueries({ queryKey: ['model-catalogue'] });
    },
  });
  const templates = useMemo(
    () => buildTemplates(catalogue.data?.connections, connections.data),
    [catalogue.data, connections.data],
  );

  const save = useMutation({
    mutationFn: (input: GroupDraft) => api.saveGroup({
      name: input.name.trim(),
      description: input.description.trim() || null,
      members: input.members,
      strategy: input.strategy,
      patterns: input.patterns,
      nested: input.nested,
      picked: input.picked,
      affinity: input.affinity,
      accounts: input.accounts,
      keys: input.keys,
      rules: input.rules,
      tiers: input.tiers,
    }),
    onSuccess: saved => {
      setDraft(null);
      setNotice(t('groupSaved', { name: saved.name }));
      void client.invalidateQueries({ queryKey: queryKeys.groups });
      void client.invalidateQueries({ queryKey: ['model-catalogue'] });
    },
  });
  const remove = useMutation({
    mutationFn: (name: string) => api.deleteGroup(name),
    onSuccess: (_data, name) => {
      setNotice(t('groupDeleted', { name }));
      void client.invalidateQueries({ queryKey: queryKeys.groups });
      void client.invalidateQueries({ queryKey: ['model-catalogue'] });
    },
  });
  const toggleGroup = useMutation({
    mutationFn: (input: { name: string; on: boolean }) => api.switchGroup(input.name, input.on),
    onSuccess: (_data, input) => {
      setNotice(t(input.on ? 'groupSwitchedOn' : 'groupSwitchedOff', { name: input.name }));
      void client.invalidateQueries({ queryKey: queryKeys.groups });
      void client.invalidateQueries({ queryKey: ['model-catalogue'] });
    },
  });
  const reorder = useMutation({
    mutationFn: (order: string[]) => api.orderGroups(order),
    onSuccess: () => { void client.invalidateQueries({ queryKey: queryKeys.groups }); },
  });
  const copyGroup = useMutation({
    mutationFn: (input: { name: string; target: string }) => api.copyGroup(input.name, input.target),
    onSuccess: data => {
      setNotice(t('groupCopied', { name: data.name }));
      void client.invalidateQueries({ queryKey: queryKeys.groups });
    },
  });
  // Drag reorder and multi-select both act on the operator's own list; the
  // gateway keeps the order, so the drop handler only sends the new sequence.
  const [dragName, setDragName] = useState<string | null>(null);
  const [overName, setOverName] = useState<string | null>(null);
  const [picking, setPicking] = useState(false);
  const [picked, setPicked] = useState<string[]>([]);
  const [shareText, setShareText] = useState<{ name: string; text: string } | null>(null);
  const shareGroup = useMutation({
    mutationFn: (name: string) => api.shareGroup(name),
    onSuccess: data => setShareText({ name: data.name, text: JSON.stringify(data, null, 2) }),
  });
  const [importText, setImportText] = useState('');
  const [importOpen, setImportOpen] = useState(false);
  const importGroup = useMutation({
    mutationFn: (input: { text: string; replace: boolean }) => api.importGroup(input.text, input.replace),
    onSuccess: data => {
      setImportText('');
      // Report every gap the import produced, not just the first kind: a nested
      // group this machine lacks is as real a gap as an unresolvable member.
      const parts = [t('groupImported', { name: data.name, members: data.members })];
      if (data.missing.length) {
        parts.push(t('groupImportedMissingMembers', { count: data.missing.length }));
      }
      if (data.missing_groups?.length) {
        parts.push(t('groupImportedMissingGroups', { count: data.missing_groups.length }));
      }
      if (data.missing_rules) {
        parts.push(t('groupImportedMissingRules', { count: data.missing_rules }));
      }
      setNotice(parts.join(' '));
      void client.invalidateQueries({ queryKey: queryKeys.groups });
      void client.invalidateQueries({ queryKey: ['model-catalogue'] });
    },
  });

  // A page may take the routing surface's place (`replaces: "routing"`). The
  // catalogue tab stays: it is not a routing control.
  const pageContributions = useQuery({
    queryKey: ['plugin-panels'],
    queryFn: () => api.pluginPanels(),
    staleTime: 30_000,
  });
  const routingPage = (pageContributions.data?.pages ?? []).find(page => page.replaces === 'routing');

  const list = connections.data ?? [];
  const groupList = (groups.data ?? []).filter(group =>
    !(group.name === 'auto' && group.members.length === 0));
  const displayName = (id: string) =>
    list.find(connection => connection.id === id)?.display_name ?? id;
  const needle = search.trim().toLocaleLowerCase();
  const visible = groupList.filter(group => {
    if (!needle) return true;
    return [
      group.name, group.description ?? '',
      ...group.members.flatMap(member => [member.model, displayName(member.source_id)]),
      ...(group.nested ?? []).map(entry => entry.name),
      ...(group.picked ? [group.picked.model] : []),
      ...(group.rules ?? []).flatMap(rule => [
        ...rule.agents,
        ...rule.targets.map(target => target.model),
      ]),
    ].join(' ').toLocaleLowerCase().includes(needle);
  });
  const autoGroups = visible.filter(automatic);
  // The stored order covers every one of the operator's groups, so a reorder
  // must be computed over the unfiltered list: sending a filtered sequence
  // would renumber only the visible rows and shuffle the rest.
  const mine = groupList.filter(group => !automatic(group));
  const myGroups = visible.filter(group => !automatic(group));
  // A group that disappears (deleted here or elsewhere) must not stay ticked.
  // The dependency is the joined names, not the array: `mine` is rebuilt on every
  // render, and an effect keyed on it would set state each time (endless loop).
  const mineNames = mine.map(group => group.name).join('|');
  useEffect(() => {
    const known = new Set(mineNames ? mineNames.split('|') : []);
    setPicked(current => {
      const next = current.filter(name => known.has(name));
      return next.length === current.length ? current : next;
    });
  }, [mineNames]);

  const foundGroups = (found.data?.groups ?? []).filter(group => {
    if (!needle) return true;
    return [group.name, group.model, ...group.members.map(member => member.display_name)]
      .join(' ').toLocaleLowerCase().includes(needle);
  });
  const foundShown = showAllFound || needle ? foundGroups : foundGroups.slice(0, 8);
  const total = groupList.length;

  const dropOn = (target: string) => {
    const order = mine.map(group => group.name);
    const from = order.indexOf(dragName ?? '');
    const to = order.indexOf(target);
    setDragName(null);
    setOverName(null);
    if (from < 0 || to < 0 || from === to) return;
    const [moved] = order.splice(from, 1);
    order.splice(to, 0, moved);
    reorder.mutate(order);
  };
  // A found group belongs to the gateway; the only way to own its order is a
  // draft. Both "make it my group" and dragging a member land here, so the drag
  // is not a dead gesture that the next refresh silently undoes.
  const adoptFound = (group: FoundGroup, members: FoundGroupMember[] = group.members) => {
    setTemplatesOpen(false);
    setDraft({
      name: group.name,
      description: t('foundAdoptDesc', { model: group.model }),
      strategy: 'order',
      members: members.map(member => ({
        source_id: member.source_id,
        model: member.model,
        weight: 1,
        enabled: true,
      })),
      patterns: [],
      nested: [],
      picked: null,
      affinity: 'off',
      accounts: [],
      keys: [],
      rules: [],
      tiers: [],
    });
  };
  const deletePicked = async () => {
    const names = mine.map(group => group.name).filter(name => picked.includes(name));
    if (!names.length) return;
    if (!await ask(t('groupDeleteSelectedConfirm', { count: names.length }))) return;
    for (const name of names) {
      // Sequential on purpose: every delete invalidates the list, and a batch
      // fired at once would race the same stored order.
      await remove.mutateAsync(name);
    }
    setPicked([]);
    setPicking(false);
  };

  return <div className="stack">
    <div className="plugins-tabs model-tabs" role="tablist" aria-label={t('modelGroups')}>
      <button type="button" role="tab" aria-selected={tab === 'groups'}
        className={`button button-small${tab === 'groups' ? ' button-primary' : ''}`}
        data-testid="models-tab-groups" onClick={() => setTab('groups')}>
        {t('groupsTabGroups')}<em>{total}</em>
      </button>
      <button type="button" role="tab" aria-selected={tab === 'models'}
        className={`button button-small${tab === 'models' ? ' button-primary' : ''}`}
        data-testid="models-tab-catalogue" onClick={() => setTab('models')}>
        {t('groupsTabModels')}
      </button>
    </div>

    {notice && <p className="notice" role="status" data-testid="group-notice">{notice}</p>}
    {/* The catalogue is the union of these connections, so a failed read has to
        be stated once at the top rather than showing an empty model list. */}
    {connections.error && <ErrorNotice error={connections.error} retry={() => { void connections.refetch(); }} />}
    {save.error && <ErrorNotice error={save.error} />}
    {remove.error && <ErrorNotice error={remove.error} />}

    {tab === 'groups' ? (routingPage
      ? <PluginPageEmbedded packageId={routingPage.package_id} title={routingPage.title || routingPage.name} />
      : <section className="panel" data-testid="group-panel">
        <div className="section-heading">
          <div>
            <h2><Layers size={18} />{t('groupsTitle')}</h2>
            <p className="hint">{t('groupsHint')}</p>
          </div>
        </div>
        <div className="group-toolbar">
          <label className="search-field discover-search">
            <Search size={16} />
            <input value={search} onChange={event => setSearch(event.target.value)}
              placeholder={t('groupSearch')} aria-label={t('groupSearch')}
              data-testid="group-search" />
          </label>
          <span className="hint">{t('groupListCount', { count: visible.length, total })}</span>
          <span className="grow" />
          <button type="button" className="button button-small" data-testid="group-import-toggle"
            aria-expanded={importOpen} onClick={() => setImportOpen(value => !value)}>
            {t('groupImport')}
          </button>
          <button type="button" className="button button-small" data-testid="group-templates"
            aria-expanded={templatesOpen} onClick={() => setTemplatesOpen(value => !value)}>
            <Sparkles size={13} />{t('groupTemplates')}
          </button>
          {mine.length > 1 && <button type="button" className="button button-small"
            aria-pressed={picking} data-testid="group-select-toggle"
            onClick={() => {
              setPicking(value => !value);
              setPicked([]);
            }}>
            {t(picking ? 'groupSelectDone' : 'groupSelect')}
          </button>}
          <button type="button" className="button button-small button-primary" data-testid="group-new"
            onClick={() => setDraft({ name: '', description: '', strategy: 'order', members: [], patterns: [], nested: [], picked: null, affinity: 'off', accounts: [], keys: [], rules: [], tiers: [] })}>
            <Plus size={13} />{t('groupNew')}
          </button>
        </div>

        {picking && <div className="group-pick-bar" data-testid="group-pick-bar">
          <span className="hint">{t('groupSelectedCount', { count: picked.length })}</span>
          <span className="grow" />
          <button type="button" className="button button-small button-danger"
            data-testid="group-delete-selected" disabled={!picked.length || remove.isPending}
            onClick={() => { void deletePicked(); }}>
            <Trash2 size={13} />{t('groupDeleteSelected')}
          </button>
          <button type="button" className="button button-small"
            data-testid="group-select-clear" disabled={!picked.length}
            onClick={() => setPicked([])}>
            {t('groupSelectClear')}
          </button>
        </div>}

        {importOpen && <div className="group-import" data-testid="group-import">
          <textarea className="code-input" rows={6} value={importText}
            placeholder={t('groupImportPlaceholder')}
            aria-label={t('groupImportPlaceholder')}
            data-testid="group-import-text"
            onChange={event => setImportText(event.target.value)} />
          <div className="actions">
            <button type="button" className="button button-small button-primary"
              data-testid="group-import-submit" disabled={!importText.trim() || importGroup.isPending}
              onClick={() => importGroup.mutate({ text: importText.trim(), replace: false })}>
              {t(importGroup.isPending ? 'working' : 'groupImportSubmit')}
            </button>
            <button type="button" className="button button-small"
              data-testid="group-import-replace" disabled={!importText.trim() || importGroup.isPending}
              onClick={() => importGroup.mutate({ text: importText.trim(), replace: true })}>
              {t('groupImportReplace')}
            </button>
            <button type="button" className="button button-small" onClick={() => { setImportOpen(false); setImportText(''); }}>
              {t('groupImportCancel')}
            </button>
            <span className="hint">{t('groupImportHint')}</span>
          </div>
          {importGroup.error && <ErrorNotice error={importGroup.error} />}
        </div>}

        {templatesOpen && <div className="group-templates" data-testid="group-template-cards">
          {templates.map(template => <article className={`group-template${template.unavailable ? ' off' : ''}`}
            key={template.id} data-testid={`group-template-${template.id}`}>
            <strong>{t(template.nameKey)}</strong>
            <p className="hint">{t(template.descKey)}</p>
            {template.unavailable
              ? <p className="hint hint-warn">{t(template.reasonKey ?? 'templateNeedTwoSources')}</p>
              : <p className="hint group-template-members">
                {template.members.slice(0, 3).map(member => `${member.model} · ${displayName(member.source_id)}`).join('、')}
                {template.members.length > 3 ? ` +${template.members.length - 3}` : ''}
              </p>}
            <button type="button" className="button button-small" disabled={template.unavailable}
              data-testid={`group-template-use-${template.id}`}
              onClick={() => {
                setDraft({
                  name: template.suggestedName,
                  description: t(template.descKey),
                  strategy: template.strategy,
                  members: template.members.map(member => ({ ...member })),
                  patterns: [],
                  nested: [],
                  picked: null,
                  affinity: 'off',
                  accounts: [],
                  keys: [],
                  rules: [],
      tiers: [],
                });
                setTemplatesOpen(false);
              }}>{t('groupTemplateUse')}</button>
          </article>)}
        </div>}

        {/* A failed group read is not an empty group list: without this branch
            the page told the operator they had no routing groups when the
            answer had simply not arrived. */}
        {groups.error ? <ErrorNotice error={groups.error} retry={() => { void groups.refetch(); }} />
          : groups.isPending ? <Loading /> : <>
          {(autoGroups.length > 0 || found.data !== undefined) && <section className="group-section" data-testid="group-section-auto">
            <div className="group-section-head">
              <h3>{t('groupsAutoTitle')}</h3>
              <span className="hint">{t('groupsAutoHint')}</span>
              <span className="grow" />
              <button type="button" role="switch" aria-checked={!!found.data?.on}
                className={`mirror-switch${found.data?.on ? ' on' : ''}`}
                data-testid="found-groups-toggle" disabled={foundToggle.isPending}
                title={t('foundGroupsHint')}
                onClick={() => foundToggle.mutate(!found.data?.on)}>
                <span>{t('foundGroupsToggle')}</span>
                <span className="mirror-track" aria-hidden="true"><i /></span>
              </button>
            </div>
            {autoGroups.map(group => <GroupRow key={group.name} group={group} connections={list}
              catalogue={catalogue.data?.connections} groups={groupList} saving={save.isPending || remove.isPending}
              deletable={false} auto onSave={value => save.mutate(value)}
              onDelete={() => { /* automatic groups are not deleted here */ }} />)}
            {!found.data?.on
              ? <p className="hint">{t('foundGroupsHint')}</p>
              : found.isPending
                ? <Loading />
                : <>
                  {!!found.data?.off?.length && <div className="found-off" data-testid="found-groups-off">
                    <span className="hint">{t('foundGroupsOffList', { count: found.data.off.length })}</span>
                    {found.data.off.slice(0, 6).map(name => <span className="catalogue-chip" key={name}>
                      {name}
                      <button type="button" className="found-off-undo" aria-label={`${t('foundGroupEnable')} ${name}`}
                        data-testid={`found-on-${name}`}
                        onClick={() => foundSwitch.mutate({ name, on: true })}>×</button>
                    </span>)}
                  </div>}
                  {!!found.data?.skippable?.length && <details className="found-skip" data-testid="found-groups-skip">
                    <summary>{t('foundSkipSummary', { count: found.data.skip?.length ?? 0 })}</summary>
                    <div className="found-skip-list">
                      {found.data.skippable.map(provider => <label key={provider.id}
                        className="found-skip-item" title={provider.id}>
                        <input type="checkbox" checked={!provider.skipped}
                          data-testid={`found-skip-${provider.id}`}
                          onChange={event => skipProvider.mutate({ id: provider.id, skip: !event.target.checked })} />
                        <span>{sanitize(provider.name)}</span>
                      </label>)}
                    </div>
                  </details>}
                  {foundGroups.length === 0
                    ? <p className="hint" data-testid="found-groups-empty">{t('foundGroupsEmpty')}</p>
                    : <>
                      <div className="found-groups-head">
                        <span className="hint">{t('foundGroupsCount', { count: foundGroups.length })}</span>
                      </div>
                      {foundShown.map(group => <FoundGroupRow key={group.name} group={group}
                        onSwitch={() => foundSwitch.mutate({ name: group.name, on: false })}
                        onAdopt={() => adoptFound(group)}
                        onReorder={members => {
                          adoptFound(group, members);
                          setNotice(t('foundReorderNotice'));
                        }} />)}
                      {foundGroups.length > 8 && !needle && <button type="button"
                        className="button button-small" data-testid="found-groups-more"
                        onClick={() => setShowAllFound(value => !value)}>
                        {t(showAllFound ? 'foundGroupsShowLess' : 'foundGroupsShowAll', { count: foundGroups.length })}
                      </button>}
                    </>}
                </>}
          </section>}

          <section className="group-section" data-testid="group-section-mine">
            <div className="group-section-head">
              <h3>{t('groupsMineTitle')}</h3>
              <span className="hint">{t('groupsMineHint')}</span>
            </div>
            {draft && <NewGroupRow initial={draft} connections={list}
              catalogue={catalogue.data?.connections} groups={groupList}
              saving={save.isPending} onSave={value => save.mutate(value)}
              onCancel={() => setDraft(null)} />}
            {myGroups.map(group => <GroupRow key={group.name} group={group} connections={list}
              catalogue={catalogue.data?.connections} groups={groupList}
              dragging={dragName === group.name}
              dragOver={overName === group.name && dragName !== group.name}
              onDragStart={() => setDragName(group.name)}
              onDragEnd={() => { setDragName(null); setOverName(null); }}
              onDragOver={event => {
                if (!dragName || dragName === group.name) return;
                // Without preventDefault the browser refuses the drop.
                event.preventDefault();
                if (overName !== group.name) setOverName(group.name);
              }}
              onDrop={event => { event.preventDefault(); dropOn(group.name); }}
              picked={picking ? picked.includes(group.name) : undefined}
              onPick={picking
                ? next => setPicked(current => next
                  ? [...current, group.name]
                  : current.filter(name => name !== group.name))
                : undefined}
              saving={save.isPending || remove.isPending || toggleGroup.isPending || reorder.isPending}
              deletable auto={false} onSave={value => save.mutate(value)}
              onSwitch={on => toggleGroup.mutate({ name: group.name, on })}
              onCopy={() => {
                void prompt.ask(t('groupCopyPrompt'), `${group.name}-copy`).then(target => {
                  if (target) copyGroup.mutate({ name: group.name, target });
                });
              }}
              onShare={() => shareGroup.mutate(group.name)}
              onDelete={() => {
                void ask(t('groupDeleteConfirm', { name: group.name })).then(ok => {
                  if (ok) remove.mutate(group.name);
                });
              }} />)}
            {!myGroups.length && !draft && <EmptyState title={t('groupsEmpty')} description={t('groupsEmptyDesc')}>
              <button type="button" className="button button-small" onClick={() => setDraft({
                name: '', description: '', strategy: 'order', members: [], patterns: [], nested: [],
                picked: null, affinity: 'off', accounts: [], keys: [], rules: [], tiers: [],
              })}><Plus size={13} />{t('groupNew')}</button>
            </EmptyState>}
            {!!needle && !visible.length && <p className="hint" data-testid="group-empty-filter">
              {t('groupNoMatch')}
            </p>}
          </section>
        </>}
      </section>)
      : <ModelCatalogue catalogue={catalogue.data} pending={catalogue.isPending}
        error={catalogue.error} retry={() => { void catalogue.refetch(); }} />}

    {/* A group as text, for another gateway. Shown in a drawer so the operator
        can copy it without a download step, and closed without touching the
        stored group. */}
    {shareText && <Drawer title={t('groupShareTitle', { name: shareText.name })} onClose={() => setShareText(null)} testId="group-share-drawer">
      <div className="stack">
        <p className="hint">{t('groupShareHint')}</p>
        <textarea className="code-input" rows={14} readOnly value={shareText.text}
          data-testid="group-share-text" aria-label={t('groupShare')} />
      </div>
    </Drawer>}
    {dialog}
    {prompt.dialog}
  </div>;
}
