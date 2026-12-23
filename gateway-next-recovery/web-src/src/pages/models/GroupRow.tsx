import { useEffect, useMemo, useState } from 'react';
import { GripVertical, Plus, Trash2 } from 'lucide-react';
import { useGroupPlan, useKeys, useStrategies } from '../../lib/queries';
import { usePreferences } from '../../components/Preferences';
import { Badge, ErrorNotice, Loading } from '../../components/UI';
import { Collapse } from '../../components/Collapse';
import { sanitize } from '../../lib/format';
import type { MessageKey } from '../../i18n';
import type {
  CatalogueConnection, FoundGroup, FoundGroupMember, GroupAffinity, GroupMemberTier, GroupRule, NestedRouteGroup,
  ProviderConnection, RouteGroup, RouteGroupMember, RouteStrategy, RouteGroupTier,
} from '../../lib/types';
import { ModelPicker } from './ModelPicker';

/** The strategies the gateway implements, in the order the picker shows them. */
const STRATEGIES: { value: RouteStrategy; label: MessageKey; hint: MessageKey }[] = [
  { value: 'order', label: 'strategyOrder', hint: 'strategyOrderHint' },
  { value: 'rotate', label: 'strategyRotate', hint: 'strategyRotateHint' },
  { value: 'weighted', label: 'strategyWeighted', hint: 'strategyWeightedHint' },
  { value: 'expiring', label: 'strategyExpiring', hint: 'strategyExpiringHint' },
  { value: 'most_left', label: 'strategyMostLeft', hint: 'strategyMostLeftHint' },
  { value: 'cheap', label: 'strategyCheap', hint: 'strategyCheapHint' },
  { value: 'fast', label: 'strategyFast', hint: 'strategyFastHint' },
  { value: 'usage', label: 'strategyUsage', hint: 'strategyUsageHint' },
  { value: 'pace', label: 'strategyPace', hint: 'strategyPaceHint' },
  { value: 'smart', label: 'strategySmart', hint: 'strategySmartHint' },
  { value: 'manual', label: 'strategyManual', hint: 'strategyManualHint' },
];

/** A relative time, so "expires in 3 days" is readable without a clock. */
export function relativeTime(at: number, language: 'zh' | 'en' = 'zh', now = Date.now()): string {
  const delta = at - now;
  const minutes = Math.round(Math.abs(delta) / 60_000);
  const future = delta >= 0;
  if (language === 'zh') {
    if (minutes < 1) return '刚刚';
    const suffix = future ? '后' : '前';
    if (minutes < 60) return `${minutes} 分钟${suffix}`;
    const hours = Math.round(minutes / 60);
    if (hours < 48) return `${hours} 小时${suffix}`;
    return `${Math.round(hours / 24)} 天${suffix}`;
  }
  const suffix = future ? '' : ' ago';
  if (minutes < 1) return `now${suffix}`;
  if (minutes < 60) return `${minutes}m${suffix}`;
  const hours = Math.round(minutes / 60);
  if (hours < 48) return `${hours}h${suffix}`;
  return `${Math.round(hours / 24)}d${suffix}`;
}

export interface GroupDraft {
  name: string;
  description: string;
  strategy: RouteStrategy;
  members: RouteGroupMember[];
  patterns: { pattern: string; weight: number }[];
  nested: NestedRouteGroup[];
  picked: { source_id: string; model: string } | null;
  affinity: GroupAffinity;
  accounts: string[];
  keys: string[];
  rules: GroupRule[];
  /** Members sent in their vendor's fast mode (magpie Group.Fast / Ultra). */
  tiers: RouteGroupTier[];
}

export function draftOf(group: RouteGroup): GroupDraft {
  return {
    name: group.name,
    description: group.description ?? '',
    strategy: group.strategy,
    members: group.members.map(member => ({
      ...member,
      enabled: member.enabled !== false,
    })),
    patterns: (group.patterns ?? []).map(entry => ({ ...entry })),
    nested: (group.nested ?? []).map(entry => ({ ...entry })),
    picked: group.picked
      ? { ...group.picked }
      : group.strategy === 'manual' && group.members[0]
        ? { source_id: group.members[0].source_id, model: group.members[0].model }
        : null,
    affinity: group.affinity ?? 'off',
    accounts: [...(group.accounts ?? [])],
    keys: [...(group.keys ?? [])],
    rules: (group.rules ?? []).map(rule => ({
      ...rule,
      agents: [...rule.agents],
      targets: rule.targets.map(target => ({ ...target })),
    })),
    tiers: (group.tiers ?? []).map(entry => ({ ...entry })),
  };
}

/** Keep a pick and rule targets inside the member list they name.
 *
 * Removing a member is the one edit that can make another control invalid; the
 * server refuses the result, so the draft repairs it first: a rule goes with its
 * last target (as the reference project does), and a manual group picks the
 * first remaining member rather than becoming unsavable.
 */
export function normalizeDraft(draft: GroupDraft): GroupDraft {
  const pairs = new Set(draft.members.map(member => `${member.source_id}\u0000${member.model}`));
  const picked = draft.picked
    && pairs.has(`${draft.picked.source_id}\u0000${draft.picked.model}`)
    ? draft.picked
    : draft.strategy === 'manual' && draft.members[0]
      ? { source_id: draft.members[0].source_id, model: draft.members[0].model }
      : null;
  const rules = draft.rules
    .map(rule => ({
      ...rule,
      targets: rule.targets.filter(target => pairs.has(`${target.source_id}\u0000${target.model}`)),
    }))
    .filter(rule => rule.targets.length > 0);
  return { ...draft, picked, rules };
}

function sameDraft(left: GroupDraft, right: GroupDraft): boolean {
  return left.name === right.name
    && left.description === right.description
    && left.strategy === right.strategy
    && left.members.length === right.members.length
    && left.members.every((member, index) => {
      const other = right.members[index];
      return member.source_id === other.source_id
        && member.model === other.model
        && member.weight === other.weight
        && (member.enabled !== false) === (other.enabled !== false);
    })
    && left.patterns.length === right.patterns.length
    && left.patterns.every((entry, index) => {
      const other = right.patterns[index];
      return entry.pattern === other.pattern && entry.weight === other.weight;
    })
    && left.nested.length === right.nested.length
    && left.nested.every((entry, index) => {
      const other = right.nested[index];
      return entry.name === other.name && entry.weight === other.weight;
    })
    && (left.picked?.source_id ?? null) === (right.picked?.source_id ?? null)
    && (left.picked?.model ?? null) === (right.picked?.model ?? null)
    && left.affinity === right.affinity
    && left.accounts.join(',') === right.accounts.join(',')
    && left.keys.join(',') === right.keys.join(',')
    && left.rules.length === right.rules.length
    && left.rules.every((rule, index) => {
      const other = right.rules[index];
      return rule.min_tokens === other.min_tokens
        && rule.images === other.images
        && (rule.effort ?? null) === (other.effort ?? null)
        && rule.agents.join(',') === other.agents.join(',')
        && rule.targets.length === other.targets.length
        && rule.targets.every((target, at) =>
          target.source_id === other.targets[at].source_id
          && target.model === other.targets[at].model);
    })
    && left.tiers.length === right.tiers.length
    && left.tiers.every((entry, index) => {
      const other = right.tiers[index];
      return entry.source_id === other.source_id && entry.model === other.model && entry.tier === other.tier;
    });
}

/** Two initials for the provider/connection tile a member row shows. */
function initials(value: string): string {
  const words = value.replace(/^magpie · /, '').split(/[\s·._-]+/).filter(Boolean);
  if (words.length > 1) return words.slice(0, 2).map(word => word[0]).join('').toUpperCase();
  return value.slice(0, 2).toUpperCase();
}

/** The server refuses deeper chains; the picker mirrors the same limit so a
 *  choice that cannot be saved is not offered in the first place. */
const MAX_NESTING = 8;

/** Every group reachable from `name` through nested references. */
function reachable(groups: Map<string, RouteGroup>, name: string): Set<string> {
  const seen = new Set<string>();
  const walk = (current: string) => {
    if (seen.has(current)) return;
    seen.add(current);
    for (const entry of groups.get(current)?.nested ?? []) walk(entry.name);
  };
  walk(name);
  return seen;
}

function nestingDepth(groups: Map<string, RouteGroup>, name: string, seen = new Set<string>()): number {
  if (seen.has(name)) return 0;
  seen.add(name);
  let depth = 0;
  for (const entry of groups.get(name)?.nested ?? []) {
    depth = Math.max(depth, 1 + nestingDepth(groups, entry.name, seen));
  }
  return depth;
}

function MemberAvatar({ name }: { name: string }) {
  return <span className="group-avatar" title={sanitize(name)} aria-hidden="true">
    {initials(name)}
  </span>;
}

/**
 * The order the gateway will actually use, and why each member stands where it
 * does. It is shown inside the open editor, not behind a second button: the
 * operator is already looking at the members when the question comes up.
 */
function PlanPanel({ group, open, connections }: {
  group: RouteGroup;
  open: boolean;
  connections: ProviderConnection[];
}) {
  const { t, language } = usePreferences();
  // A collected group can hold dozens of members. Showing every one of them in
  // the plan as well as in the editor doubled a 65-member group's height; the
  // plan starts folded for a large group and is capped once opened.
  const [visible, setVisible] = useState(group.members.length <= 12);
  const [all, setAll] = useState(false);
  const plan = useGroupPlan(group.name, open && visible);
  if (!open) return null;
  if (!visible) return <button type="button" className="button button-small"
    data-testid={`group-plan-toggle-${group.name}`} onClick={() => setVisible(true)}>
    {t('planShow', { count: group.members.length })}
  </button>;
  if (plan.isPending) return <Loading />;
  if (plan.error) return <ErrorNotice error={plan.error} retry={() => { void plan.refetch(); }} />;
  const members = plan.data?.members ?? [];
  if (!members.length) return <p className="hint" data-testid={`group-plan-empty-${group.name}`}>{t('planEmpty')}</p>;
  const shown = all ? members : members.slice(0, 12);
  return <div className="group-plan" data-testid={`group-plan-${group.name}`}>
    <p className="hint">{t('groupPlanHint')}</p>
    {plan.data?.strategy_fallback &&
      <p className="notice notice-warning" data-testid={`group-plan-fallback-${group.name}`}>
        {t('groupStrategyFallback', { reason: plan.data.strategy_fallback })}
      </p>}
    <ol className="group-plan-list">
      {shown.map(member => <li key={`${member.source_id}-${member.model}`} data-state={member.state}>
        <span className="group-position">{member.position + 1}</span>
        <span className="mono">{sanitize(member.model)}</span>
        <span className="hint">· {sanitize(connections.find(connection => connection.id === member.source_id)?.display_name ?? member.source_id)}</span>
        <span className="group-plan-state">
          {member.busy && <span title={t('planBusyHint')}>
            <Badge tone="warning">{t('planBusy', { percent: member.load ?? 0 })}</Badge>
          </span>}
          {!member.busy && member.load != null && <span className="hint">
            {t('planLoad', { percent: member.load })}
          </span>}
          {member.state === 'ready' && <Badge tone="good">{t('planReady')}</Badge>}
          {member.state === 'unknown' && <span title={t('allowanceUnknownHint')}>
            <Badge tone="neutral">{t('planUnknown')}</Badge>
          </span>}
          {member.state === 'spent' && <Badge tone="warning">{t('planSpent')}</Badge>}
          {member.state === 'cooling' && <Badge tone="warning">
            {t('planCooling', { when: relativeTime(member.cooling_until ?? Date.now(), language) })}
          </Badge>}
          {member.left_share != null && <span className="hint">
            {t('planLeft', { percent: Math.round(member.left_share * 100) })}
          </span>}
          {member.expires_at != null && <span className="hint">
            {t('planExpires', { when: relativeTime(member.expires_at, language) })}
          </span>}
        </span>
      </li>)}
    </ol>
    {members.length > 12 && <button type="button" className="button button-small"
      data-testid={`group-plan-more-${group.name}`} onClick={() => setAll(value => !value)}>
      {t(all ? 'planShowLess' : 'planShowAll', { count: members.length })}
    </button>}
  </div>;
}

function StrategySelect({ value, onChange, saving, name, allowManual }: {
  value: RouteStrategy;
  onChange: (value: RouteStrategy) => void;
  saving: boolean;
  name: string;
  /** `free` is collected automatically, so a fixed member cannot stay valid. */
  allowManual: boolean;
}) {
  const { t } = usePreferences();
  const catalogue = useStrategies(true);
  const pluginStrategies = catalogue.data?.plugins ?? [];
  const options = allowManual ? STRATEGIES : STRATEGIES.filter(item => item.value !== 'manual');
  const current = STRATEGIES.find(item => item.value === value);
  const currentHint = current ? t(current.hint) : t('strategyPluginHint');
  return <div className="group-strategy group-field-row">
    <span className="group-field-label">{t('groupStrategy')}</span>
    <select value={value} disabled={saving}
      aria-label={t('groupStrategy')}
      title={currentHint}
      data-testid={`group-strategy-${name}`}
      onChange={event => onChange(event.target.value as RouteStrategy)}>
      {options.map(item => <option key={item.value} value={item.value}>{t(item.label)}</option>)}
      {pluginStrategies.length > 0 && <optgroup label={t('strategyPluginGroup')}>
        {pluginStrategies.map(item => <option key={item.id} value={item.id}>{item.id}</option>)}
      </optgroup>}
      {!current && !pluginStrategies.some(item => item.id === value) &&
        <option value={value}>{value}</option>}
    </select>
    <span className="hint">{currentHint}</span>
  </div>;
}

/**
 * Groups held inside this group.
 *
 * A nested group contributes its own expanded members at the position of the
 * reference, so an operator can compose a small private group, a free pool and a
 * regional set without copying their members and re-copying them on every edit.
 * Choices that would form a cycle or exceed the depth cap are not offered: the
 * server refuses both, and a picker that lets the operator pick an impossible
 * value only produces an error message after Save.
 */
function NestedGroups({ draft, onChange, groups, saving }: {
  draft: GroupDraft;
  onChange: (draft: GroupDraft) => void;
  groups: RouteGroup[];
  saving: boolean;
}) {
  const { t } = usePreferences();
  const [pick, setPick] = useState('');
  const byName = useMemo(() => new Map(groups.map(group => [group.name, group])), [groups]);
  const chosen = new Set(draft.nested.map(entry => entry.name));
  const blocked = (candidate: string): boolean => {
    if (candidate === draft.name) return true;
    if (reachable(byName, candidate).has(draft.name)) return true;
    return nestingDepth(byName, candidate) + 1 > MAX_NESTING;
  };
  const options = groups.filter(group => !chosen.has(group.name) && !blocked(group.name));
  const updateWeight = (index: number, weight: number) => {
    if (!Number.isFinite(weight) || weight < 1 || weight > 1000) return;
    onChange({
      ...draft,
      nested: draft.nested.map((entry, at) => at === index ? { ...entry, weight } : entry),
    });
  };
  return <section className="group-sub" data-testid="group-nested">
    <div className="group-sub-head">
      <h5>{t('groupNested')}</h5>
      {!!draft.nested.length && <Badge tone="neutral">{draft.nested.length}</Badge>}
      <span className="hint">{t('groupNestedHint')}</span>
    </div>
    {draft.nested.length > 0 && <ul className="group-pattern-list">
      {draft.nested.map((entry, index) => <li key={entry.name}>
        <code>group/{sanitize(entry.name)}</code>
        {draft.strategy === 'weighted' && <label className="group-weight" title={t('groupWeightHint')}>
          <input type="number" min={1} max={1000} value={entry.weight} disabled={saving}
            aria-label={`${t('groupWeight')} group/${sanitize(entry.name)}`}
            onChange={event => updateWeight(index, Number(event.target.value))} />
        </label>}
        <button type="button" className="icon-button button-danger" aria-label={t('groupNestedRemove')}
          disabled={saving} data-testid={`group-nested-remove-${index}`}
          onClick={() => onChange({
            ...draft,
            nested: draft.nested.filter((_, at) => at !== index),
          })}><Trash2 size={12} /></button>
      </li>)}
    </ul>}
    <div className="group-add">
      <select value={pick} disabled={saving || options.length === 0}
        aria-label={t('groupNestedPick')} data-testid="group-nested-select"
        onChange={event => setPick(event.target.value)}>
        <option value="">{options.length ? t('groupNestedPick') : t('groupNestedNone')}</option>
        {options.map(group => <option key={group.name} value={group.name}>
          {group.name}{group.enabled ? '' : ` · ${t('groupDisabledBadge')}`}
        </option>)}
      </select>
      <button type="button" className="button button-small" disabled={saving || !pick}
        data-testid="group-nested-add"
        onClick={() => {
          if (!pick) return;
          onChange({ ...draft, nested: [...draft.nested, { name: pick, weight: 1 }] });
          setPick('');
        }}>{t('groupNestedAdd')}</button>
      <span className="hint">{t('groupNestedExamples')}</span>
    </div>
  </section>;
}

/** The one member a manual group sends every request to. */
function ManualPick({ draft, onChange, connections, saving }: {
  draft: GroupDraft;
  onChange: (draft: GroupDraft) => void;
  connections: ProviderConnection[];
  saving: boolean;
}) {
  const { t } = usePreferences();
  const nameOf = (id: string) => connections.find(connection => connection.id === id)?.display_name ?? id;
  const index = draft.members.findIndex(member =>
    draft.picked?.source_id === member.source_id && draft.picked?.model === member.model);
  return <div className="group-field-row">
    <span className="group-field-label">{t('groupManualPick')}</span>
    <select value={index >= 0 ? String(index) : ''} disabled={saving || !draft.members.length}
      data-testid="group-manual-pick"
      aria-label={t('groupManualPick')} title={t('groupManualPickHint')}
      onChange={event => {
        const member = draft.members[Number(event.target.value)];
        if (!member) return;
        onChange({ ...draft, picked: { source_id: member.source_id, model: member.model } });
      }}>
      {!draft.members.length && <option value="">{t('groupManualNoMembers')}</option>}
      {draft.members.map((member, at) => <option key={`${member.source_id}:${member.model}`} value={at}>
        {member.model} · {nameOf(member.source_id)}
      </option>)}
    </select>
    <span className="hint">{t('groupManualPickHint')}</span>
  </div>;
}

function AffinitySelect({ draft, onChange, saving }: {
  draft: GroupDraft;
  onChange: (draft: GroupDraft) => void;
  saving: boolean;
}) {
  const { t } = usePreferences();
  const hints: Record<GroupAffinity, MessageKey> = {
    off: 'affinityOffHint',
    session: 'affinitySessionHint',
    turn: 'affinityTurnHint',
    auto: 'affinityAutoHint',
    strict: 'affinityStrictHint',
  };
  return <div className="group-field-row">
    <span className="group-field-label">{t('groupAffinity')}</span>
    <select value={draft.affinity} disabled={saving} data-testid="group-affinity"
      aria-label={t('groupAffinity')} title={t(hints[draft.affinity])}
      onChange={event => onChange({ ...draft, affinity: event.target.value as GroupAffinity })}>
      <option value="off">{t('affinityOff')}</option>
      <option value="session">{t('affinitySession')}</option>
      <option value="turn">{t('affinityTurn')}</option>
      <option value="auto">{t('affinityAuto')}</option>
      <option value="strict">{t('affinityStrict')}</option>
    </select>
    <span className="hint">{t(hints[draft.affinity])}</span>
  </div>;
}

/** A list of checkboxes over connections, with the chosen ids kept in order. */
function AccountScope({ draft, onChange, connections, saving }: {
  draft: GroupDraft;
  onChange: (draft: GroupDraft) => void;
  connections: ProviderConnection[];
  saving: boolean;
}) {
  const { t } = usePreferences();
  const [filter, setFilter] = useState('');
  const chosen = new Set(draft.accounts);
  const stale = draft.accounts.filter(id => !connections.some(connection => connection.id === id));
  const needle = filter.trim().toLowerCase();
  const visible = connections.filter(connection =>
    !needle || `${connection.display_name} ${connection.provider_id}`.toLowerCase().includes(needle));
  const toggle = (id: string, on: boolean) => onChange({
    ...draft,
    accounts: on ? [...draft.accounts, id] : draft.accounts.filter(entry => entry !== id),
  });
  return <section className="group-sub" data-testid="group-accounts">
    <div className="group-sub-head">
      <h5>{t('groupAccountsTitle')}</h5>
      <Badge tone={draft.accounts.length ? 'accent' : 'neutral'}>{draft.accounts.length}</Badge>
      <span className="hint" title={t('groupAccountsHint')}>
        {draft.accounts.length ? t('groupAccountsHint') : t('groupAccountsAny')}
      </span>
    </div>
    <input value={filter} onChange={event => setFilter(event.target.value)}
      placeholder={t('groupScopeFilter')} aria-label={t('groupScopeFilter')}
      className="group-scope-filter" data-testid="group-accounts-filter" />
    <div className="group-scope-list">
      {visible.map(connection => <label key={connection.id} className="group-scope-item"
        title={connection.id}>
        <input type="checkbox" checked={chosen.has(connection.id)} disabled={saving}
          data-testid={`group-account-${connection.id}`}
          onChange={event => toggle(connection.id, event.target.checked)} />
        <span className="group-scope-name">{sanitize(connection.display_name)}</span>
        <span className="hint group-scope-meta">{sanitize(connection.provider_id)}</span>
      </label>)}
    </div>
    {!!stale.length && <p className="hint hint-warn">
      {t('groupScopeStale', { ids: stale.join(', ') })}
      <button type="button" className="button button-small" disabled={saving}
        data-testid="group-accounts-clear-stale"
        onClick={() => onChange({ ...draft, accounts: draft.accounts.filter(id => !stale.includes(id)) })}>
        {t('groupScopeClearStale')}
      </button>
    </p>}
  </section>;
}

/** The gateway keys allowed to call this group; none means any key. */
function KeyScope({ draft, onChange, saving }: {
  draft: GroupDraft;
  onChange: (draft: GroupDraft) => void;
  saving: boolean;
}) {
  const { t } = usePreferences();
  const keys = useKeys();
  const chosen = new Set(draft.keys);
  const list = keys.data ?? [];
  // Two keys can carry the same label (imported fixtures really do). The prefix
  // cannot tell them apart: `sanitize` redacts anything shaped like a gateway
  // key, so every prefix rendered as `[REDACTED]`. The id is not a secret and is
  // the only thing that differs, so it is shown — and only when it is needed.
  const sameLabel = new Map<string, number>();
  for (const key of list) sameLabel.set(key.label, (sameLabel.get(key.label) ?? 0) + 1);
  const toggle = (id: string, on: boolean) => onChange({
    ...draft,
    keys: on ? [...draft.keys, id] : draft.keys.filter(entry => entry !== id),
  });
  return <section className="group-sub" data-testid="group-keys">
    <div className="group-sub-head">
      <h5>{t('groupKeysTitle')}</h5>
      <Badge tone={draft.keys.length ? 'accent' : 'neutral'}>{draft.keys.length}</Badge>
      <span className="hint" title={t('groupKeysHint')}>
        {draft.keys.length ? t('groupKeysHint') : t('groupKeysAny')}
      </span>
    </div>
    {keys.isPending ? <Loading /> : list.length === 0
      ? <p className="hint">{t('groupKeysNone')}</p>
      : <div className="group-scope-list">
        {list.map(key => <label key={key.id} className="group-scope-item" title={key.id}>
          <input type="checkbox" checked={chosen.has(key.id)} disabled={saving}
            data-testid={`group-key-${key.id}`}
            onChange={event => toggle(key.id, event.target.checked)} />
          <span className="group-scope-name">{sanitize(key.label)}</span>
          {(sameLabel.get(key.label) ?? 1) > 1
            && <span className="hint mono group-scope-meta">#{key.id.slice(0, 8)}</span>}
        </label>)}
      </div>}
  </section>;
}

/** Parse the comma-separated agent field into the labels the server stores. */
function parseAgents(text: string): string[] {
  return text.split(',')
    .map(agent => agent.trim().toLowerCase())
    .filter(agent => agent.length > 0 && agent.length <= 64)
    .slice(0, 8);
}

/** The agent field keeps the text being typed even while it cannot be parsed. */
function AgentsField({ value, disabled, testId, onChange }: {
  value: string[];
  disabled: boolean;
  testId: string;
  onChange: (agents: string[]) => void;
}) {
  const { t } = usePreferences();
  const [text, setText] = useState(value.join(', '));
  useEffect(() => {
    if (parseAgents(text).join(',') !== value.join(',')) setText(value.join(', '));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [value]);
  return <input value={text} disabled={disabled} maxLength={520}
    placeholder={t('groupRuleAgentsPlaceholder')} aria-label={t('groupRuleAgents')}
    data-testid={testId}
    onChange={event => {
      setText(event.target.value);
      onChange(parseAgents(event.target.value));
    }} />;
}

const EFFORT_LEVELS = ['low', 'medium', 'high', 'xhigh', 'max'] as const;

const TIER_WORDS: GroupMemberTier[] = ['standard', 'fast', 'ultrafast'];

const TIER_LABELS: Record<GroupMemberTier, MessageKey> = {
  standard: 'groupTierStandard',
  fast: 'groupTierFast',
  ultrafast: 'groupTierUltrafast',
};

/** Per-member fast-mode tier (magpie Group.Fast / Group.Ultra). A member with
 *  no entry is standard and sends no service_tier field. */
function TierScope({ draft, onChange, connections, saving }: {
  draft: GroupDraft;
  onChange: (draft: GroupDraft) => void;
  connections: ProviderConnection[];
  saving: boolean;
}) {
  const { t } = usePreferences();
  const nameOf = (id: string) => connections.find(connection => connection.id === id)?.display_name ?? id;
  const raise = draft.members.filter(member => tierOf(draft, member) !== 'standard').length;
  return <section className="group-sub" data-testid="group-tiers">
    <div className="group-sub-head">
      <h5>{t('groupTiersTitle')}</h5>
      {!!raise && <Badge tone="accent">{raise}</Badge>}
      <span className="hint">{t('groupTiersHint')}</span>
    </div>
    {draft.members.length === 0 && <p className="hint">{t('groupEmptyWarning')}</p>}
    <ul className="group-tier-list">
      {draft.members.map((member, index) => {
        const tier = tierOf(draft, member);
        return <li key={`${member.source_id}:${member.model}`} data-testid={`group-tier-row-${index}`}>
          <span className="mono">{sanitize(member.model)}</span>
          <span className="hint">· {sanitize(nameOf(member.source_id))}</span>
          <select value={tier} disabled={saving}
            aria-label={`${t('groupTierLabel')} ${sanitize(member.model)}`}
            title={t('groupTierHint')}
            data-testid={`group-tier-${index}`}
            onChange={event => onChange(withTier(draft, member, event.target.value as GroupMemberTier))}>
            {TIER_WORDS.map(word => <option key={word} value={word}>{t(TIER_LABELS[word])}</option>)}
          </select>
        </li>;
      })}
    </ul>
  </section>;
}

/** The tier a member currently carries in the draft; absent means standard. */
function tierOf(draft: GroupDraft, member: Pick<RouteGroupMember, 'source_id' | 'model'>): GroupMemberTier {
  return draft.tiers.find(entry => entry.source_id === member.source_id && entry.model === member.model)?.tier ?? 'standard';
}

/** Set or clear one member's fast-mode tier in the draft. */
function withTier(draft: GroupDraft, member: Pick<RouteGroupMember, 'source_id' | 'model'>, tier: GroupMemberTier): GroupDraft {
  const rest = draft.tiers.filter(entry => !(entry.source_id === member.source_id && entry.model === member.model));
  return {
    ...draft,
    tiers: tier === 'standard' ? rest : [...rest, { source_id: member.source_id, model: member.model, tier }],
  };
}

/** Ordered rules that put chosen members first when a turn matches. */
function RulesEditor({ draft, onChange, connections, saving }: {
  draft: GroupDraft;
  onChange: (draft: GroupDraft) => void;
  connections: ProviderConnection[];
  saving: boolean;
}) {
  const { t } = usePreferences();
  const nameOf = (id: string) => connections.find(connection => connection.id === id)?.display_name ?? id;
  const update = (index: number, rule: GroupRule) => onChange({
    ...draft,
    rules: draft.rules.map((entry, at) => at === index ? rule : entry),
  });
  const add = () => {
    const first = draft.members[0];
    if (!first) return;
    onChange({
      ...draft,
      rules: [...draft.rules, {
        min_tokens: 0,
        images: false,
        effort: null,
        agents: [],
        targets: [{ source_id: first.source_id, model: first.model }],
      }],
    });
  };
  return <section className="group-sub" data-testid="group-rules">
    <div className="group-sub-head">
      <h5>{t('groupRulesTitle')}</h5>
      {!!draft.rules.length && <Badge tone="neutral">{draft.rules.length}</Badge>}
      <span className="hint">{t('groupRulesHint')}</span>
    </div>
    {draft.strategy === 'manual' && <p className="hint hint-warn">{t('groupRulesManual')}</p>}
    {draft.rules.map((rule, index) => <div className="group-rule" key={index}
      data-testid={`group-rule-${index}`}>
      <div className="group-rule-head">
        <strong>{t('groupRuleN', { n: index + 1 })}</strong>
        <span className="hint">{t('groupRuleWhen')}</span>
        <span className="grow" />
        <button type="button" className="icon-button button-danger" aria-label={t('groupRuleRemove')}
          disabled={saving} data-testid={`group-rule-remove-${index}`}
          onClick={() => onChange({ ...draft, rules: draft.rules.filter((_, at) => at !== index) })}>
          <Trash2 size={12} />
        </button>
      </div>
      <div className="group-rule-conditions">
        <label className="field field-inline">
          <span>{t('groupRuleTokens')}</span>
          <input type="number" min={0} max={10000000} value={rule.min_tokens || ''}
            placeholder={t('groupRuleAny')} disabled={saving}
            data-testid={`group-rule-tokens-${index}`}
            onChange={event => {
              const value = Number(event.target.value);
              update(index, {
                ...rule,
                min_tokens: Number.isFinite(value) && value > 0 ? Math.min(Math.floor(value), 10000000) : 0,
              });
            }} />
        </label>
        <label className="group-rule-check">
          <input type="checkbox" checked={rule.images} disabled={saving}
            data-testid={`group-rule-images-${index}`}
            onChange={event => update(index, { ...rule, images: event.target.checked })} />
          {t('groupRuleImages')}
        </label>
        <label className="field field-inline">
          <span>{t('groupRuleEffort')}</span>
          <select value={rule.effort ?? ''} disabled={saving}
            data-testid={`group-rule-effort-${index}`}
            onChange={event => update(index, {
              ...rule,
              effort: (event.target.value || null) as GroupRule['effort'],
            })}>
            <option value="">{t('groupRuleAny')}</option>
            <option value="on">{t('groupRuleEffortOn')}</option>
            {EFFORT_LEVELS.map(level => <option key={level} value={level}>≥ {level}</option>)}
          </select>
        </label>
        <label className="field field-inline">
          <span>{t('groupRuleAgents')}</span>
          <AgentsField value={rule.agents} disabled={saving} testId={`group-rule-agents-${index}`}
            onChange={agents => update(index, { ...rule, agents })} />
        </label>
      </div>
      <div className="group-rule-targets">
        <span className="hint">{t('groupRuleTargets')}</span>
        {rule.targets.map((target, at) => <span className="catalogue-chip"
          key={`${target.source_id}:${target.model}`}>
          {sanitize(target.model)} · {sanitize(nameOf(target.source_id))}
          <button type="button" className="found-off-undo" disabled={saving}
            aria-label={t('groupRuleRemoveTarget')}
            data-testid={`group-rule-target-remove-${index}-${at}`}
            onClick={() => update(index, {
              ...rule,
              targets: rule.targets.filter((_, entry) => entry !== at),
            })}>×</button>
        </span>)}
        <select value="" disabled={saving || !draft.members.length}
          aria-label={t('groupRuleAddTarget')} data-testid={`group-rule-target-add-${index}`}
          onChange={event => {
            const member = draft.members[Number(event.target.value)];
            if (!member) return;
            update(index, {
              ...rule,
              targets: [...rule.targets, { source_id: member.source_id, model: member.model }],
            });
          }}>
          <option value="">{t('groupRuleAddTarget')}</option>
          {draft.members.map((member, at) => <option key={`${member.source_id}:${member.model}`}
            value={at}
            disabled={rule.targets.some(target =>
              target.source_id === member.source_id && target.model === member.model)}>
            {member.model} · {nameOf(member.source_id)}
          </option>)}
        </select>
      </div>
    </div>)}
    <button type="button" className="button button-small" disabled={saving || !draft.members.length}
      data-testid="group-rule-add" onClick={add}>
      <Plus size={12} />{t('groupRuleAdd')}
    </button>
  </section>;
}

function MemberList({ draft, onChange, connections, saving }: {
  draft: GroupDraft;
  onChange: (draft: GroupDraft) => void;
  connections: ProviderConnection[];
  saving: boolean;
}) {
  const { t } = usePreferences();
  // A collected group can hold dozens of members; rendering every editable row
  // made opening `free` (65 members) paint hundreds of nodes at once. Show the
  // first twelve and let the operator expand the rest on demand.
  const [showAll, setShowAll] = useState(false);
  // Dragging a row onto another moves it there. The arrows stay: they are the
  // keyboard path, and a folded list cannot be dragged past its twelfth row.
  const [dragAt, setDragAt] = useState<number | null>(null);
  const [overAt, setOverAt] = useState<number | null>(null);
  const collapsible = draft.members.length > 12;
  const visibleMembers = showAll || !collapsible ? draft.members : draft.members.slice(0, 12);
  const nameOf = (id: string) => connections.find(connection => connection.id === id)?.display_name ?? id;
  const move = (from: number, to: number) => {
    if (to < 0 || to >= draft.members.length) return;
    const members = [...draft.members];
    const [moved] = members.splice(from, 1);
    members.splice(to, 0, moved);
    onChange({ ...draft, members });
  };
  const endDrag = () => { setDragAt(null); setOverAt(null); };
  return <>
    <ol className="group-members">{visibleMembers.map((member, index) => {
    const paused = member.enabled === false;
    const classes = [
      paused ? 'paused' : '',
      dragAt === index ? 'dragging' : '',
      overAt === index && dragAt !== index ? 'drag-over' : '',
    ].filter(Boolean).join(' ');
    return <li key={`${member.source_id}-${member.model}`} className={classes || undefined}
      onDragOver={event => {
        // Without both guards the row's own drop handler (group order) would
        // also see this drag and reorder the groups underneath the member.
        if (dragAt == null) return;
        event.preventDefault();
        event.stopPropagation();
        if (overAt !== index) setOverAt(index);
      }}
      onDrop={event => {
        if (dragAt == null) return;
        event.preventDefault();
        event.stopPropagation();
        move(dragAt, index);
        endDrag();
      }}>
      <span className={saving ? 'group-grip member-grip off' : 'group-grip member-grip'}
        draggable={!saving}
        role="button" tabIndex={-1}
        title={t('groupMemberDragHint')}
        aria-label={`${t('groupMemberDragHint')} ${sanitize(member.model)}`}
        data-testid={`group-member-grip-${index}`}
        onDragStart={event => {
          event.stopPropagation();
          event.dataTransfer.setData('text/plain', `${member.source_id}:${member.model}`);
          event.dataTransfer.effectAllowed = 'move';
          setDragAt(index);
        }}
        onDragEnd={endDrag}>
        <GripVertical size={12} />
      </span>
      <span className="group-position">{index + 1}</span>
      <input type="checkbox" checked={!paused} disabled={saving}
        aria-label={`${t('groupMemberEnabled')} ${sanitize(member.model)}`}
        data-testid={`group-member-enabled-${index}`}
        onChange={() => onChange({
          ...draft,
          members: draft.members.map((entry, at) => at === index
            ? { ...entry, enabled: entry.enabled === false }
            : entry),
        })} />
      <MemberAvatar name={nameOf(member.source_id)} />
      <span className="mono">{sanitize(member.model)}</span>
      <span className="hint">· {sanitize(nameOf(member.source_id))}</span>
      {paused && <Badge tone="neutral">{t('groupMemberPaused')}</Badge>}
      {draft.strategy === 'weighted' && <label className="group-weight" title={t('groupWeightHint')}>
        <input type="number" min={1} max={1000} value={member.weight} disabled={saving || paused}
          aria-label={`${t('groupWeight')} ${sanitize(member.model)}`}
          onChange={event => {
            const weight = Number(event.target.value);
            if (!Number.isFinite(weight) || weight < 1 || weight > 1000) return;
            onChange({
              ...draft,
              members: draft.members.map((entry, at) => at === index ? { ...entry, weight } : entry),
            });
          }} />
      </label>}
      {/* No up/down buttons: the grip already moves a row anywhere, and two more
          controls per row pushed the model name into an ellipsis. */}
      <button type="button" className="icon-button button-danger" aria-label={t('groupRemoveMember')} disabled={saving}
        data-testid={`group-member-remove-${index}`}
        onClick={() => onChange({ ...draft, members: draft.members.filter((_, at) => at !== index) })}>
        <Trash2 size={13} />
      </button>
    </li>;
    })}</ol>
    {collapsible && <button type="button" className="button button-small" data-testid="group-members-more"
      onClick={() => setShowAll(value => !value)}>
      {t(showAll ? 'planShowLess' : 'planShowAll', { count: draft.members.length })}
    </button>}
  </>;
}

/**
 * One group's editor body, shared by an existing group and a new one.
 *
 * Editing is local until Save: the old row saved on every arrow and every
 * keystroke, which made a mistake impossible to review before it reached the
 * gateway. The plan is only shown for the stored group; a draft says so.
 */
function EditorBody({
  draft, onChange: rawOnChange, connections, catalogue, groups, saving, isNew, dirty, editorName, onSave, onCancel, onDelete, planGroup,
}: {
  draft: GroupDraft;
  onChange: (draft: GroupDraft) => void;
  connections: ProviderConnection[];
  catalogue: CatalogueConnection[] | undefined;
  /** Every stored group, for the nested-group picker. */
  groups: RouteGroup[];
  saving: boolean;
  isNew?: boolean;
  dirty: boolean;
  editorName: string;
  onSave: () => void;
  onCancel: () => void;
  onDelete?: () => void;
  planGroup?: RouteGroup;
}) {
  const { t } = usePreferences();
  const [patternInput, setPatternInput] = useState('');
  // Every edit passes through the repair step, so removing a member cannot
  // leave a manual pick or a rule target naming it.
  const onChange = (next: GroupDraft) => rawOnChange(normalizeDraft(next));
  const hasMembers = draft.members.length > 0 || draft.patterns.length > 0 || draft.nested.length > 0;
  const memberPairs = useMemo(
    () => new Set(draft.members.map(member => `${member.source_id}:${member.model}`)),
    [draft.members],
  );
  const patternError = patternInput.trim() && !/^(free:)?[^/\s]+\/.+$/.test(patternInput.trim())
    ? t('groupPatternInvalid')
    : null;
  const headerNote = !hasMembers
    ? t('groupEmptyWarning')
    : draft.members.length === 0 && draft.patterns.length > 0 && draft.nested.length === 0
      ? t('groupPatternOnlyWarning')
      : null;
  // The closed summary of the advanced block: what is actually configured, so
  // folding it away cannot hide a scope or a rule that is still in force.
  const advancedItems = [
    draft.affinity !== 'off' ? t('groupAffinity') : '',
    draft.patterns.length ? `${t('groupPatterns')} ×${draft.patterns.length}` : '',
    draft.nested.length ? `${t('groupNested')} ×${draft.nested.length}` : '',
    draft.accounts.length ? `${t('groupAccountsTitle')} ×${draft.accounts.length}` : '',
    draft.keys.length ? `${t('groupKeysTitle')} ×${draft.keys.length}` : '',
    draft.rules.length ? `${t('groupRulesTitle')} ×${draft.rules.length}` : '',
  ].filter(Boolean);
  return <div className="group-editor">
    {isNew && <label className="field">
      <span>{t('groupName')}</span>
      <input value={draft.name} maxLength={256} data-testid="group-name-input"
        placeholder={t('groupNamePlaceholder')}
        onChange={event => onChange({ ...draft, name: event.target.value })} />
    </label>}

    {/* What a group is edited for: which members serve it, in what order. The
        strategy sits here because it decides what the order means; everything
        else is folded away below. */}
    <section className="group-block" data-testid="group-block-members">
      <div className="group-block-head">
        <h4>{t('groupBlockMembers')}</h4>
        <Badge tone={draft.members.length ? 'neutral' : 'warning'}>{draft.members.length}</Badge>
        <span className="hint">{t('groupBlockMembersHint')}</span>
      </div>
      <div className="group-block-body">
        <StrategySelect value={draft.strategy} saving={saving} name={editorName}
          allowManual={editorName !== 'free'}
          onChange={strategy => onChange({ ...draft, strategy })} />
        {draft.strategy === 'manual' && <ManualPick draft={draft} onChange={onChange}
          connections={connections} saving={saving} />}
        {headerNote && <p className="hint hint-warn">{headerNote}</p>}
        <MemberList draft={draft} onChange={onChange} connections={connections} saving={saving} />
        <div className="group-add">
          <ModelPicker catalogue={catalogue} disabled={saving}
            isMember={(sourceId, model) => memberPairs.has(`${sourceId}:${model}`)}
            onPick={(sourceId, model) => onChange({
              ...draft,
              members: [...draft.members, { source_id: sourceId, model, weight: 1 }],
            })} />
          <span className="hint">{t('groupAddModelHint')}</span>
        </div>
      </div>
    </section>

    {/* Folded by default: a group is usually just members in an order, and five
        always-open blocks turned one row into a page of scroll. `<details>` keeps
        every control in the DOM, so the crawl and the tests still reach them. */}
    <details className="group-block group-block-advanced" data-testid="group-advanced">
      <summary className="group-block-head">
        <h4>{t('groupBlockAdvanced')}</h4>
        <span className="hint">{advancedItems.length
          ? t('groupAdvancedConfigured', { list: advancedItems.join(' · ') })
          : t('groupAdvancedNone')}</span>
      </summary>
      <div className="group-block-body">
        <AffinitySelect draft={draft} onChange={onChange} saving={saving} />

        {/* A pattern member covers models this machine publishes later, which is
            why it is stored as text and expanded at request time. */}
        <section className="group-sub" data-testid="group-patterns">
          <div className="group-sub-head">
            <h5>{t('groupPatterns')}</h5>
            {!!draft.patterns.length && <Badge tone="neutral">{draft.patterns.length}</Badge>}
            <span className="hint">{t('groupPatternsHint')}</span>
          </div>
          {draft.patterns.length > 0 && <ul className="group-pattern-list">
            {draft.patterns.map((entry, index) => <li key={entry.pattern}>
              <code>{sanitize(entry.pattern)}</code>
              {draft.strategy === 'weighted' && <span className="hint">×{entry.weight}</span>}
              <button type="button" className="icon-button button-danger" aria-label={t('groupPatternRemove')}
                disabled={saving} data-testid={`group-pattern-remove-${index}`}
                onClick={() => onChange({
                  ...draft,
                  patterns: draft.patterns.filter((_, at) => at !== index),
                })}><Trash2 size={12} /></button>
            </li>)}
          </ul>}
          <div className="group-add">
            <input value={patternInput} maxLength={256} disabled={saving}
              placeholder={t('groupPatternPlaceholder')}
              aria-label={t('groupPatterns')}
              data-testid="group-pattern-input"
              onChange={event => setPatternInput(event.target.value)}
              onKeyDown={event => {
                if (event.key !== 'Enter') return;
                event.preventDefault();
                const value = patternInput.trim();
                if (!value || patternError) return;
                onChange({ ...draft, patterns: [...draft.patterns, { pattern: value, weight: 1 }] });
                setPatternInput('');
              }} />
            <button type="button" className="button button-small" disabled={saving || !patternInput.trim() || !!patternError}
              data-testid="group-pattern-add"
              onClick={() => {
                const value = patternInput.trim();
                onChange({ ...draft, patterns: [...draft.patterns, { pattern: value, weight: 1 }] });
                setPatternInput('');
              }}>{t('groupPatternAdd')}</button>
            <span className="hint">{patternError ?? t('groupPatternExamples')}</span>
          </div>
        </section>

        <NestedGroups draft={draft} onChange={onChange} groups={groups} saving={saving} />
        <TierScope draft={draft} onChange={onChange} connections={connections} saving={saving} />
        <AccountScope draft={draft} onChange={onChange} connections={connections} saving={saving} />
        <KeyScope draft={draft} onChange={onChange} saving={saving} />
        <RulesEditor draft={draft} onChange={onChange} connections={connections} saving={saving} />
      </div>
    </details>

    {planGroup && (dirty ? <p className="hint">{t('groupPlanDirty')}</p>
      : <PlanPanel group={planGroup} open connections={connections} />)}
    <div className="group-actions">
      <button type="button" className="button button-primary button-small" data-testid="group-save"
        disabled={saving || !dirty || !draft.name.trim()} onClick={onSave}>{t('groupSave')}</button>
      <button type="button" className="button button-small" data-testid="group-cancel"
        disabled={saving} onClick={onCancel}>{t('groupCancel')}</button>
      {onDelete && <button type="button" className="button button-small button-danger" data-testid="group-delete"
        disabled={saving} onClick={onDelete}><Trash2 size={13} />{t('groupDelete')}</button>}
    </div>
  </div>;
}

/**
 * The members of a closed group row, in one line: `provider · model`, joined
 * by ` → ` when the group tries them in order (the reference's member line),
 * or `, ` for the other strategies. A paused member is marked. Long lists are
 * cut to four names plus `+N`; the full list is in the row's title.
 */
function GroupMembersLine({ group, connections }: { group: RouteGroup; connections: ProviderConnection[] }) {
  const { t } = usePreferences();
  const nameOf = (id: string) => connections.find(connection => connection.id === id)?.display_name ?? id;
  const count = group.members.length;
  if (!count && !group.patterns?.length && !group.nested?.length) return null;
  const label = (member: RouteGroupMember) => {
    // A non-default weight only means something on a weighted group; printing
    // "weight 1" on every member of every group would just be noise.
    const weight = group.strategy === 'weighted' && member.weight !== 1
      ? ` (${t('groupMemberWeight', { weight: member.weight })})`
      : '';
    const paused = member.enabled === false ? ` (${t('groupMemberPaused')})` : '';
    return `${nameOf(member.source_id)} · ${member.model}${weight}${paused}`;
  };
  const LIMIT = 4;
  const shown = group.members.slice(0, LIMIT);
  const rest = count - shown.length;
  const join = group.strategy === 'order' ? ' → ' : ', ';
  const parts = shown.map(label).join(join) + (rest > 0 ? ` ${t('groupMembersMore', { count: rest })}` : '');
  const title = group.members.map(label).join(join);
  return <div className="group-members-line" data-testid={`group-members-line-${group.name}`} title={title}>
    {!!group.members.length && <span className="group-members-text">{sanitize(parts)}</span>}
    {!!group.nested?.length && <span className="hint">{t('groupNestedCount', { count: group.nested.length })}</span>}
    {!!group.patterns?.length && <span className="hint">{t('groupPatternsCount', { count: group.patterns.length })}</span>}
  </div>;
}

/**
 * The routing of a closed row, switchable in place: the reference lets the
 * operator click the row's routing tag and pick another mode without opening
 * the editor. Rendered outside the head button (a control nested in a button is
 * invalid and would also toggle the row), and only while the row is closed, so
 * a change can never overwrite an open draft.
 */
function InlineStrategy({ group, saving, onChange }: {
  group: RouteGroup;
  saving: boolean;
  onChange: (value: RouteStrategy) => void;
}) {
  const { t } = usePreferences();
  const current = STRATEGIES.find(item => item.value === group.strategy);
  return <select className="group-strategy-select" disabled={saving}
    aria-label={t('groupStrategy')}
    title={current ? t(current.hint) : t('groupStrategyInlineHint')}
    data-testid={`group-strategy-${group.name}`}
    value={group.strategy}
    onChange={event => onChange(event.target.value as RouteStrategy)}>
    {STRATEGIES.map(item => <option key={item.value} value={item.value}>{t(item.label)}</option>)}
  </select>;
}

export function GroupRow({ group, connections, catalogue, groups, saving, deletable, auto, onSave, onDelete, onSwitch, onCopy, onShare, onDragStart, onDragEnd, onDragOver, onDrop, dragging, dragOver, picked, onPick }: {
  group: RouteGroup;
  connections: ProviderConnection[];
  catalogue: CatalogueConnection[] | undefined;
  /** Every stored group, so this row's editor can nest one. */
  groups: RouteGroup[];
  saving: boolean;
  deletable: boolean;
  auto: boolean;
  onSave: (draft: GroupDraft) => void;
  onDelete: () => void;
  onSwitch?: (on: boolean) => void;
  onCopy?: () => void;
  onShare?: () => void;
  /** Drag-to-reorder: the container owns the order, the row reports the events. */
  onDragStart?: () => void;
  onDragEnd?: () => void;
  onDragOver?: (event: React.DragEvent) => void;
  onDrop?: (event: React.DragEvent) => void;
  dragging?: boolean;
  dragOver?: boolean;
  /** Present only in selection mode: whether this row is ticked. */
  picked?: boolean;
  onPick?: (picked: boolean) => void;
}) {
  const { t } = usePreferences();
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState<GroupDraft>(() => draftOf(group));
  const dirty = !sameDraft(draft, draftOf(group));

  // A save from elsewhere (the free collector, another tab) must be reflected
  // while the row is closed; an open draft is the operator's and is left alone.
  useEffect(() => {
    if (!dirty) setDraft(draftOf(group));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [group, dirty]);

  return <div className={`group-row${open ? ' open' : ''}${group.enabled ? '' : ' off'}${dragging ? ' dragging' : ''}${dragOver ? ' drag-over' : ''}`}
    data-testid={`group-${group.name}`}
    onDragOver={onDragOver} onDrop={onDrop}>
    <div className="group-head-row">
      {onPick && <input type="checkbox" className="group-pick" checked={!!picked}
        aria-label={`${t('groupSelectOne')} ${group.name}`}
        data-testid={`group-pick-${group.name}`}
        onChange={event => onPick(event.target.checked)} />}
      {onDragStart && <span className="group-grip" draggable
        title={t('groupDragHint')}
        data-testid={`group-grip-${group.name}`}
        onDragStart={event => {
          // A drag needs some payload to start in Chrome; the real order is kept
          // in the container's state.
          event.dataTransfer.setData('text/plain', group.name);
          event.dataTransfer.effectAllowed = 'move';
          onDragStart();
        }}
        onDragEnd={() => onDragEnd?.()}>
        <GripVertical size={14} />
      </span>}
      {/* No up/down pair: the grip reorders the list, and two arrows here meant
          the head row lost that width to buttons nobody used. */}
      <button type="button" className="group-head stacked" aria-expanded={open}
        data-testid={`group-head-${group.name}`} onClick={() => setOpen(value => !value)}>
        <span className="group-head-title">
          <span className={open ? 'category-chevron open' : 'category-chevron'} aria-hidden="true">▸</span>
          <strong className="mono">{sanitize(group.name)}</strong>
          <code className="group-ref">group/{sanitize(group.name)}</code>
          {auto && <Badge tone="accent">{t('groupAutoBadge')}</Badge>}
          {!group.enabled && <Badge tone="neutral">{t('groupDisabledBadge')}</Badge>}
          <Badge tone={group.members.length || group.patterns?.length || group.nested?.length ? 'accent' : 'warning'}>
            {t('groupMemberCount', {
              count: group.members.length + (group.patterns?.length ?? 0) + (group.nested?.length ?? 0),
            })}
          </Badge>
          {!!group.nested?.length && <span className="hint">{t('groupNestedCount', { count: group.nested.length })}</span>}
          {group.strategy === 'manual' && !!group.picked &&
            <span className="hint">{t('groupManualBadge', { model: group.picked.model })}</span>}
          {!!group.affinity && group.affinity !== 'off' &&
            <Badge tone="neutral">{t(group.affinity === 'strict' ? 'affinityStrict' : group.affinity === 'turn' ? 'affinityTurn' : group.affinity === 'auto' ? 'affinityAuto' : 'affinitySession')}</Badge>}
          {!!group.accounts?.length && <span className="hint">{t('groupAccounts', { count: group.accounts.length })}</span>}
          {!!group.keys?.length && <span className="hint">{t('groupKeys', { count: group.keys.length })}</span>}
          {!!group.rules?.length && <span className="hint">{t('groupRulesCount', { count: group.rules.length })}</span>}
          {!group.members.length && !group.patterns?.length && !group.nested?.length && <span className="hint">{t('groupEmptyWarning')}</span>}
          {!group.members.length && !!group.patterns?.length && !group.nested?.length && <span className="hint">{t('groupPatternOnlyWarning')}</span>}
        </span>
        <GroupMembersLine group={group} connections={connections} />
      </button>
      {!open && <InlineStrategy group={group} saving={saving}
        onChange={value => onSave({ ...draftOf(group), strategy: value })} />}
      {onSwitch && <label className="entity-switch" title={t('groupSwitchHint')}>
        <input type="checkbox" checked={group.enabled} disabled={saving}
          aria-label={`${t('groupSwitch')} ${group.name}`}
          data-testid={`group-switch-${group.name}`}
          onChange={event => onSwitch(event.target.checked)} />
      </label>}
    </div>
    <Collapse open={open} testId={`group-body-${group.name}`}>
      <EditorBody draft={draft} onChange={setDraft} connections={connections} catalogue={catalogue}
        groups={groups}
        saving={saving} dirty={dirty} editorName={group.name} onSave={() => onSave(draft)} onCancel={() => setDraft(draftOf(group))}
        onDelete={deletable ? onDelete : undefined} planGroup={group} />
      {(onCopy || onShare) && <div className="group-actions">
        {onCopy && <button type="button" className="button button-small" data-testid={`group-copy-${group.name}`}
          onClick={onCopy}>{t('groupCopy')}</button>}
        {onShare && <button type="button" className="button button-small" data-testid={`group-share-${group.name}`}
          onClick={onShare}>{t('groupShare')}</button>}
      </div>}
    </Collapse>
  </div>;
}

export function NewGroupRow({ initial, connections, catalogue, groups, saving, onSave, onCancel }: {
  initial: GroupDraft;
  connections: ProviderConnection[];
  catalogue: CatalogueConnection[] | undefined;
  groups: RouteGroup[];
  saving: boolean;
  onSave: (draft: GroupDraft) => void;
  onCancel: () => void;
}) {
  const { t } = usePreferences();
  const [draft, setDraft] = useState<GroupDraft>(initial);
  useEffect(() => setDraft(initial), [initial]);
  return <div className="group-row new" data-testid="group-draft">
    <div className="group-head">
      <strong>{t('groupNew')}</strong>
      <Badge tone="neutral">{t('groupDraftBadge')}</Badge>
    </div>
    <EditorBody draft={draft} onChange={setDraft} connections={connections} catalogue={catalogue}
      groups={groups}
      saving={saving} isNew dirty editorName="new" onSave={() => onSave(draft)} onCancel={onCancel} />
  </div>;
}

/** A computed group: read-only, because editing it would make it a group of the
 *  operator's and the gateway would stop maintaining it. Dragging a member is
 *  the one edit offered in place: it hands the new order to the caller, which
 *  turns the group into a draft of the operator's own. */
export function FoundGroupRow({ group, onAdopt, onReorder, onSwitch }: {
  group: FoundGroup;
  onAdopt?: () => void;
  /** Called with the reordered members; the caller opens a draft. */
  onReorder?: (members: FoundGroupMember[]) => void;
  onSwitch?: (on: boolean) => void;
}) {
  const { t } = usePreferences();
  const [open, setOpen] = useState(false);
  const [dragAt, setDragAt] = useState<number | null>(null);
  const [overAt, setOverAt] = useState<number | null>(null);
  // One member cannot be reordered, and a group without a draft target would
  // offer a drag that goes nowhere.
  const canDrag = !!onReorder && group.members.length > 1;
  const endDrag = () => { setDragAt(null); setOverAt(null); };
  const dropOn = (target: number) => {
    if (dragAt == null || dragAt === target) { endDrag(); return; }
    const members = [...group.members];
    const [moved] = members.splice(dragAt, 1);
    members.splice(target, 0, moved);
    endDrag();
    onReorder?.(members);
  };
  return <div className="group-row found" data-testid={`found-group-${group.name}`}>
    <div className="group-head-row">
      <button type="button" className="group-head" aria-expanded={open}
        data-testid={`found-head-${group.name}`} onClick={() => setOpen(value => !value)}>
        <span className={open ? 'category-chevron open' : 'category-chevron'} aria-hidden="true">▸</span>
        <strong className="mono">{sanitize(group.name)}</strong>
        <code className="group-ref">{sanitize(group.ref)}</code>
        <Badge tone="accent">{t('groupAutoBadge')}</Badge>
        <Badge tone="neutral">{t('foundProviders', { count: group.providers })}</Badge>
        <span className="hint">{t('groupMemberCount', { count: group.members.length })}</span>
      </button>
      {!!group.members.length && <div className="group-members-line"
        data-testid={`found-members-line-${group.name}`}
        title={group.members.map(member => `${member.display_name} · ${member.model}`).join(' → ')}>
        <span className="group-members-text">{sanitize(
          group.members.slice(0, 4).map(member => `${member.display_name} · ${member.model}`).join(' → ')
          + (group.members.length > 4 ? ` ${t('groupMembersMore', { count: group.members.length - 4 })}` : ''),
        )}</span>
      </div>}
      {onSwitch && <label className="entity-switch" title={t('foundSwitchHint')}>
        <input type="checkbox" checked
          aria-label={`${t('groupSwitch')} ${group.name}`}
          data-testid={`found-switch-${group.name}`}
          onChange={() => onSwitch(false)} />
      </label>}
    </div>
    <Collapse open={open} testId={`found-body-${group.name}`}>
      <ol className="group-members">{group.members.map((member, index) =>
        <li key={`${member.source_id}-${member.model}`}
          className={[
            dragAt === index ? 'dragging' : '',
            overAt === index && dragAt !== index ? 'drag-over' : '',
          ].filter(Boolean).join(' ') || undefined}
          onDragOver={event => {
            if (dragAt == null) return;
            event.preventDefault();
            event.stopPropagation();
            if (overAt !== index) setOverAt(index);
          }}
          onDrop={event => {
            if (dragAt == null) return;
            event.preventDefault();
            event.stopPropagation();
            dropOn(index);
          }}>
          {canDrag && <span className="group-grip member-grip"
            draggable
            role="button" tabIndex={-1}
            title={t('foundGroupDragHint')}
            aria-label={`${t('foundGroupDragHint')} ${sanitize(member.display_name)}`}
            data-testid={`found-member-grip-${group.name}-${index}`}
            onDragStart={event => {
              event.stopPropagation();
              event.dataTransfer.setData('text/plain', `${member.source_id}:${member.model}`);
              event.dataTransfer.effectAllowed = 'move';
              setDragAt(index);
            }}
            onDragEnd={endDrag}>
            <GripVertical size={12} />
          </span>}
          <MemberAvatar name={member.display_name} />
          <span className="mono">{sanitize(member.model)}</span>
          <span className="hint">· {sanitize(member.display_name)}</span>
          {canDrag && <span className="group-position">{index + 1}</span>}
        </li>)}
      </ol>
      <p className="hint">{canDrag ? t('foundGroupDragOn') : t('foundGroupHint')}</p>
      {onAdopt && <div className="group-actions">
        <button type="button" className="button button-small" data-testid={`found-adopt-${group.name}`}
          onClick={onAdopt}>{t('foundAdopt')}</button>
      </div>}
    </Collapse>
  </div>;
}
