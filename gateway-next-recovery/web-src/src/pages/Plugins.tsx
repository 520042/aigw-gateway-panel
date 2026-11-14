import { Boxes, FileCode2, PackageCheck } from 'lucide-react';
import { usePlugins } from '../lib/queries';
import { usePreferences } from '../components/Preferences';
import { Badge, EmptyState, ErrorNotice, Loading, PageHeading, RefreshButton } from '../components/UI';
import { describeErrorCode } from '../i18n/errors';
import { sanitize } from '../lib/format';
import type { MessageKey } from '../i18n';
import type { Plugin } from '../lib/types';

import { pluginFields, pluginRunnable, pluginSchemaSupported, pluginText } from '../lib/pluginFields';

/** Manifest claims, not a promise that each transport is executed. */
const capabilities: { key: 'chat' | 'streaming' | 'tool_calling' | 'embeddings' | 'vision'; label: MessageKey }[] = [
  { key: 'chat', label: 'pluginChat' },
  { key: 'streaming', label: 'pluginStreaming' },
  { key: 'tool_calling', label: 'pluginToolCalling' },
  { key: 'embeddings', label: 'pluginEmbeddings' },
  { key: 'vision', label: 'pluginVision' },
];

export function PluginsPage() {
  const { t, language } = usePreferences();
  const query = usePlugins();
  const plugins = query.data?.plugins ?? [];
  const skipped = query.data?.skipped ?? [];
  return <div className="page stack">
    <PageHeading title={t('plugins')} description={t('pluginsDesc')}>
      <RefreshButton refresh={() => { void query.refetch(); }} busy={query.isFetching} />
    </PageHeading>
    {query.error && <ErrorNotice error={query.error} retry={() => { void query.refetch(); }} />}
    {query.isPending ? <Loading /> : !plugins.length && !query.error
      ? <section className="panel"><EmptyState title={t('pluginsNone')} description={t('pluginsDesc')} /></section>
      : <div className="plugin-grid">{plugins.map(plugin => <PluginCard key={plugin.id} plugin={plugin} />)}</div>}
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
