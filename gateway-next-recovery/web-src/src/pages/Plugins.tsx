import { useMemo, useState } from 'react';
import { Boxes, ChevronRight, FileCode2, PackageCheck, Search } from 'lucide-react';
import { usePlugins } from '../lib/queries';
import { usePreferences } from '../components/Preferences';
import { Badge, EmptyState, ErrorNotice, Loading, PageHeading, RefreshButton } from '../components/UI';
import { describeErrorCode } from '../i18n/errors';
import { sanitize } from '../lib/format';
import type { MessageKey } from '../i18n';
import type { Plugin, PluginCategory } from '../lib/types';

import { pluginCategory, pluginFields, pluginRunnable, pluginSchemaSupported, pluginText } from '../lib/pluginFields';

/** Manifest claims, not a promise that each transport is executed. */
const capabilities: { key: 'chat' | 'streaming' | 'tool_calling' | 'embeddings' | 'vision'; label: MessageKey }[] = [
  { key: 'chat', label: 'pluginChat' },
  { key: 'streaming', label: 'pluginStreaming' },
  { key: 'tool_calling', label: 'pluginToolCalling' },
  { key: 'embeddings', label: 'pluginEmbeddings' },
  { key: 'vision', label: 'pluginVision' },
];

/** Display order: the lane this gateway exists for first, then adjacent abilities. */
const CATEGORY_ORDER: PluginCategory[] = ['chat', 'credential', 'embedding', 'retrieval', 'other'];
const CATEGORY_LABEL: Record<PluginCategory, MessageKey> = {
  chat: 'pluginCatChat',
  credential: 'pluginCatCredential',
  embedding: 'pluginCatEmbedding',
  retrieval: 'pluginCatRetrieval',
  other: 'pluginCatOther',
};
/**
 * Cards shown per category before offering the rest.
 *
 * Every manifest currently declares `chat`, so the first category holds all 39
 * and the page is 9600px tall with a single disclosure open. The category view is
 * honest — there really is only one lane today — but the list still needs a
 * bound, or "collapsed by category" does nothing.
 */
const CARDS_PER_CATEGORY = 12;

const CATEGORY_HINT: Record<PluginCategory, MessageKey> = {
  chat: 'pluginCatChatHint',
  credential: 'pluginCatCredentialHint',
  embedding: 'pluginCatEmbeddingHint',
  retrieval: 'pluginCatRetrievalHint',
  other: 'pluginCatOtherHint',
};

export function PluginsPage() {
  const { t, language } = usePreferences();
  const query = usePlugins();
  const plugins = query.data?.plugins ?? [];
  const skipped = query.data?.skipped ?? [];
  const [search, setSearch] = useState('');
  // Which categories the operator collapsed. `null` means "no choice made yet",
  // and the first populated category opens while the rest close — the page then
  // reads as an overview of lanes rather than 39 equal cards.
  const [expanded, setExpanded] = useState<Set<string> | null>(null);
  const needle = search.trim().toLowerCase();
  // Searched fields are the protocol surface only. A platform name must not be
  // findable here: this page answers "which protocols exist", and a hit on a
  // vendor name would make it a second source list.
  const matches = useMemo(() => plugins.filter(plugin => !needle
    || plugin.id.toLowerCase().includes(needle)
    || plugin.name.toLowerCase().includes(needle)
    || plugin.adapter_kind.toLowerCase().includes(needle)
    || pluginText(plugin.name_i18n, language, plugin.name).toLowerCase().includes(needle)), [plugins, needle, language]);
  const groups = useMemo(() => CATEGORY_ORDER
    .map(category => ({ category, items: matches.filter(plugin => pluginCategory(plugin) === category) }))
    .filter(group => group.items.length > 0), [matches]);
  const openSet = expanded ?? new Set([groups[0]?.category].filter(Boolean) as PluginCategory[]);
  // Per-category "show all", so opening one lane does not expand every lane.
  const [showAll, setShowAll] = useState<Set<string>>(new Set());
  function toggle(category: PluginCategory) {
    setExpanded(() => {
      const next = new Set(openSet);
      if (next.has(category)) next.delete(category);
      else next.add(category);
      return next;
    });
  }
  return <div className="page stack">
    <PageHeading title={t('plugins')} description={t('pluginsProtocolOnly')}>
      <RefreshButton refresh={() => { void query.refetch(); }} busy={query.isFetching} />
    </PageHeading>
    {query.error && <ErrorNotice error={query.error} retry={() => { void query.refetch(); }} />}
    {query.isPending ? <Loading /> : !plugins.length && !query.error
      ? <section className="panel"><EmptyState title={t('pluginsNone')} description={t('pluginsDesc')} /></section>
      : <>
        <section className="panel"><label className="search-field"><Search size={16} />
          <input aria-label={t('pluginsSearchProtocol')} placeholder={t('pluginsSearchProtocol')} value={search} onChange={event => setSearch(event.target.value)} />
        </label>
          <p className="hint" role="status">{t('pluginResults', { shown: matches.length, total: plugins.length })}</p>
        </section>
        {!matches.length && <section className="panel"><EmptyState title={t('noPluginMatches')}><button className="button" onClick={() => setSearch('')}>{t('clearFilter')}</button></EmptyState></section>}
        {groups.map(({ category, items }) => {
          // A search hit must be visible, or the box would hide its own results.
          const open = needle.length > 0 || openSet.has(category);
          const shown = showAll.has(category) || needle.length > 0 ? items : items.slice(0, CARDS_PER_CATEGORY);
          const hidden = items.length - shown.length;
          return <section className="panel category-panel" key={category} data-testid={`plugin-category-${category}`}>
            {/* A category is a disclosure, not a page tab: the operator sees how
                many lanes exist without paging, and only the active one expands. */}
            <button type="button" className="category-toggle" aria-expanded={open} onClick={() => toggle(category)}>
              <ChevronRight size={16} className={open ? 'category-chevron open' : 'category-chevron'} />
              <h2>{t(CATEGORY_LABEL[category])}</h2>
              <Badge tone="neutral">{t('pluginCategoryCount', { count: items.length })}</Badge>
              <span className="hint category-hint">{t(CATEGORY_HINT[category])}</span>
            </button>
            {open && <>
              <div className="plugin-grid">{shown.map(plugin => <PluginCard key={plugin.id} plugin={plugin} />)}</div>
              {hidden > 0 && <div className="catalogue-more">
                <button className="button button-small" data-testid={`plugin-show-all-${category}`}
                  onClick={() => setShowAll(previous => new Set(previous).add(category))}>
                  {t('catalogueShowAll', { hidden, total: items.length })}
                </button>
              </div>}
            </>}
          </section>;
        })}
      </>}
    {skipped.length > 0 && <section className="panel">
      <div className="section-heading"><h2>{t('pluginsSkipped', { count: skipped.length })}</h2><Badge tone="warning">{t('pluginSource')}</Badge></div>
      <p className="hint">{t('pluginsSkippedHint')}</p>
      <ul className="plugin-skipped">{skipped.map(entry => <li key={`${entry.manifest}-${entry.code}`}>
        <FileCode2 size={15} /><code>{sanitize(entry.manifest)}</code>
        <span className="hint">{describeErrorCode(entry.code, language) ?? sanitize(entry.code)}</span>
      </li>)}</ul>
    </section>}
  </div>;
}

function PluginCard({ plugin }: { plugin: Plugin }) {
  const { t, language } = usePreferences();
  const runnable = pluginRunnable(plugin);
  const unsupported = !pluginSchemaSupported(plugin, pluginFields(plugin, t));
  const profile = plugin.protocol_profile;
  return <article className="panel plugin-card" data-testid={`plugin-${plugin.id}`}>
    <div className="plugin-header"><span className="source-icon"><Boxes size={19} /></span>
      <div className="source-identity"><h2>{pluginText(plugin.name_i18n, language, plugin.name)}</h2><code>{sanitize(plugin.id)}</code></div>
      <div className="badges"><Badge tone={plugin.built_in ? 'accent' : 'good'}>{t(plugin.built_in ? 'pluginsBuiltIn' : 'pluginsExternal')}</Badge></div>
    </div>
    {(plugin.description_i18n || plugin.description) && <p className="hint">{pluginText(plugin.description_i18n, language, plugin.description ?? '')}</p>}
    <div><Badge tone={runnable ? 'good' : 'warning'}>{t(runnable ? 'pluginRunnable' : 'pluginNotRunnable')}</Badge></div>
    {plugin.unavailable_reason && <p className="notice notice-warning">{sanitize(plugin.unavailable_reason)}</p>}
    {unsupported && <p className="notice notice-warning">{t('pluginUnsupportedFields')}</p>}
    {profile && <dl className="source-meta">
      <div><dt>{t('pluginChatPath')}</dt><dd><code>{sanitize(profile.chat_path)}</code></dd></div>
      <div><dt>{t('pluginModelsPath')}</dt><dd><code>{sanitize(profile.models_path)}</code></dd></div>
      <div><dt>{t('pluginCredentialPlacement')}</dt><dd><code>{profile.auth_placement}{profile.auth_header ? ` · ${sanitize(profile.auth_header)}` : ''}</code></dd></div>
      {profile.api_version_header && <div><dt>{t('pluginApiVersion')}</dt><dd><code>{sanitize(profile.api_version_header)}: {sanitize(profile.api_version ?? '')}</code></dd></div>}
    </dl>}
    <div className="source-meta">
      <span>{t('pluginApiVersion')} <code>v{plugin.api_version}</code></span>
      <span>{t('pluginAdapterKind')} <code>{sanitize(plugin.adapter_kind)}</code></span>
      <span>{t('version')} <code>{sanitize(plugin.version)}</code></span>
      {plugin.manifest && <span>{t('pluginSource')} <code>{sanitize(plugin.manifest)}</code></span>}
    </div>
    <h3>{t('pluginAdvertised')}</h3>
    <div className="model-tags" aria-label={t('pluginAdvertised')}>{capabilities.map(({ key, label }) =>
      <div key={key} className={plugin[key] ? undefined : 'model-chip-off'}>
        <code>{t(label)}</code>
        <Badge tone={plugin[key] ? 'good' : 'neutral'}>{t(plugin[key] ? 'yes' : 'pluginNotSupported')}</Badge>
      </div>)}</div>
    <p className="hint"><PackageCheck size={14} /> {t('pluginExecutionHint')}</p>
  </article>;
}
