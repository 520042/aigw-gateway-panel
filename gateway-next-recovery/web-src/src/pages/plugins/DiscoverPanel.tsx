import { useEffect, useMemo, useState, type ReactNode } from 'react';
import { useMutation, useQuery } from '@tanstack/react-query';
import {
  ArrowRight, Check, Download, RefreshCw, Search, Store, Tag,
} from 'lucide-react';
import { api, ApiError } from '../../lib/api';
import { installAndEnable } from '../../lib/packageInstall';
import type {
  InstalledPackage, MarketEntry, MarketState, MarketStats, PackageUpdates,
  ProviderConnection, TaggedPlugin,
} from '../../lib/types';
import { Badge, ErrorNotice, Loading } from '../../components/UI';
import { Drawer } from '../../components/Drawer';
import { usePreferences } from '../../components/Preferences';
import { useConfirm } from '../../components/Confirm';
import { formatDate, sanitize } from '../../lib/format';
import type { MessageKey } from '../../i18n';

const KIND_ORDER = ['provider', 'middleware', 'agent', 'tools', 'page', 'search', 'routing'];
const KIND_LABEL: Record<string, MessageKey> = {
  provider: 'marketKindProvider',
  middleware: 'marketKindMiddleware',
  agent: 'marketKindAgent',
  tools: 'marketKindTools',
  page: 'marketKindPage',
  search: 'marketKindSearch',
  routing: 'marketKindRouting',
};

export function replacesOf(entry: MarketEntry): string[] {
  const value = entry.replaces as unknown;
  if (Array.isArray(value)) return value.filter((item): item is string => typeof item === 'string');
  if (typeof value === 'string' && value) return [value];
  return [];
}

const NPM_NAME = /^(?:@[a-z0-9][a-z0-9._~-]*\/)?[a-z0-9][a-z0-9._~-]*$/;

export function kindLabel(kind: string): MessageKey {
  return KIND_LABEL[kind] ?? 'marketKindOther';
}

/** Only an absolute URL (or inline data) can be an <img> source. The registry
 *  also stores brand *names* such as `cline` or `gemini-color`; those are not
 *  URLs, and putting them in `src` resolved against the console and 404ed. */
function iconHref(icon: string | null | undefined): string | null {
  return icon && /^(https?:|data:)/i.test(icon) ? icon : null;
}

/** A deterministic tile for a package without a usable logo: the reference's
 *  own fallback is initials, not a generic box. */
function logoFallback(entry: Pick<MarketEntry, 'package' | 'name'>): { text: string; hue: number } {
  const label = (entry.name || entry.package.replace(/^@[^/]+\//, '')).trim();
  const words = label.split(/[\s._-]+/).filter(Boolean);
  const text = (words.length > 1
    ? words.slice(0, 2).map(word => word[0]).join('')
    : label.slice(0, 2)).toUpperCase() || 'PL';
  let hash = 0;
  for (const ch of entry.package) hash = (hash * 31 + ch.charCodeAt(0)) >>> 0;
  return { text, hue: hash % 360 };
}

export function PluginLogo({ entry, size = 34 }: {
  entry: Pick<MarketEntry, 'package' | 'name' | 'icon'>;
  size?: number;
}) {
  const [failed, setFailed] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const href = iconHref(entry.icon);
  // A remote icon that never answers (a vendor host that hangs rather than
  // 404s) otherwise leaves a blank tile forever. Four seconds is enough for a
  // normal logo; after that the initials are more useful than an empty box.
  useEffect(() => {
    if (!href || loaded || failed) return;
    const timer = window.setTimeout(() => setFailed(true), 8000);
    return () => window.clearTimeout(timer);
  }, [href, loaded, failed]);
  if (href && !failed) {
    return <img className="discover-logo" src={href} width={size} height={size}
      alt="" loading="eager" referrerPolicy="no-referrer"
      onLoad={() => setLoaded(true)} onError={() => setFailed(true)} />;
  }
  const fallback = logoFallback(entry);
  return <span className="discover-logo fallback brand-initials"
    style={{ width: size, height: size, background: `hsl(${fallback.hue} 48% 36%)`, fontSize: Math.max(10, Math.round(size * 0.34)) }}
    aria-hidden="true">{fallback.text}</span>;
}

/** The same logo rules for a repository entry, whose icon can also be a brand
 *  name rather than a URL. */
export function TaggedLogo({ plugin, size = 34 }: { plugin: TaggedPlugin; size?: number }) {
  const label = plugin.package || plugin.repo || plugin.spec;
  return <PluginLogo entry={{ package: label, name: label, icon: plugin.icon }} size={size} />;
}

function downloadText(value: number | null | undefined): string | null {
  if (value === null || value === undefined || value <= 0) return null;
  if (value >= 1_000_000) return `${(value / 1_000_000).toFixed(1)}m`;
  if (value >= 1_000) return `${(value / 1_000).toFixed(1)}k`;
  return String(value);
}

export interface DiscoverPanelProps {
  market: MarketState | undefined;
  marketError?: unknown;
  stats: MarketStats | undefined;
  packages: InstalledPackage[];
  connections: ProviderConnection[];
  updates: PackageUpdates | undefined;
  refreshing: boolean;
  onRefresh: () => void;
  onChanged: () => void;
  onManage: (packageName: string) => void;
}

/**
 * Discover, modelled on magpie's Plugins › Discover: the week's picks on top
 * (one pick, the most downloaded, the ones that replace built-ins), then the
 * catalogue as shelves by kind, with origin/sort/search filters. A card's main
 * action installs the newest exact version and enables it; details stay in a
 * drawer so the grid keeps its density.
 */
/**
 * One Discover card, whatever catalogue it came from.
 *
 * The reference project does not put tagged repositories in a section of their
 * own: a repository's kind (from its `package.json`) puts it in the same
 * Provider/Middleware/Agent/Tools/Page shelves as the curated catalogue, and the
 * kind filter counts both. A separate "GitHub tags" shelf reads as a different
 * kind of thing, which it is not — it is the same list with a different source.
 */
type DiscoverItem =
  | { source: 'registry'; entry: MarketEntry; category: string }
  | { source: 'github'; plugin: TaggedPlugin; category: string };

/**
 * Which shelf a tagged repository belongs on.
 *
 * `tagged.json` only names the kinds that are *not* providers, so an entry with
 * no kind is a provider plugin — that is what magpie does with a package that
 * has a module and declares no other hook. `hooks` are the gateway's request
 * hooks, which this console runs as middleware.
 */
function taggedCategory(plugin: TaggedPlugin): string {
  switch (plugin.kind) {
    case 'agent': return 'agent';
    case 'page': return 'page';
    case 'middleware': return 'middleware';
    case 'hooks': return 'middleware';
    case 'tools': return 'tools';
    case 'search': return 'search';
    case 'routing': return 'routing';
    default: return 'provider';
  }
}

function itemHot(item: DiscoverItem, hotOf: (entry: MarketEntry) => number): number {
  return item.source === 'registry' ? hotOf(item.entry) : (item.plugin.stars ?? 0);
}

function itemName(item: DiscoverItem): string {
  return item.source === 'registry'
    ? item.entry.name
    : (item.plugin.package || item.plugin.repo || item.plugin.spec);
}

function itemMatches(item: DiscoverItem, needle: string): boolean {
  if (!needle) return true;
  const hay = item.source === 'registry'
    ? [item.entry.name, item.entry.package, ...item.entry.providers,
        item.entry.summary?.en ?? '', item.entry.summary?.zh ?? '']
    : [item.plugin.package, item.plugin.repo ?? '', item.plugin.owner ?? '', item.plugin.description ?? ''];
  return hay.join(' ').toLocaleLowerCase().includes(needle);
}

/** Cards shown per shelf before "see all". */
const SHELF_ROWS = 6;

export function DiscoverPanel({
  market, marketError, stats, packages, connections, updates, refreshing, onRefresh, onChanged, onManage,
}: DiscoverPanelProps) {
  const { t, language } = usePreferences();
  const { ask, dialog } = useConfirm();
  const [search, setSearch] = useState('');
  const [kind, setKind] = useState('');
  const [origin, setOrigin] = useState<'all' | 'community' | 'third' | 'github'>('all');
  const [sort, setSort] = useState<'hot' | 'name'>('hot');
  const [detail, setDetail] = useState<MarketEntry | null>(null);
  // A tagged repository's own preview. It is not a MarketEntry — it has a repo,
  // stars and a commit instead of a curated summary and providers.
  const [taggedDetail, setTaggedDetail] = useState<TaggedPlugin | null>(null);
  // Versions learned from a preview. The card shows one as soon as it is known,
  // so opening the preview once fills the card instead of leaving it blank.
  const [resolvedVersions, setResolvedVersions] = useState<Record<string, string>>({});
  const [notice, setNotice] = useState<string | null>(null);
  // Versions this panel just updated. `onChanged` rechecks every installed
  // package, which is a network round trip; until it returns, the card must not
  // offer the same update again (that is the path to a 409).
  const [handledUpdates, setHandledUpdates] = useState<Record<string, string>>({});
  const [manualSpec, setManualSpec] = useState('');
  const [manualError, setManualError] = useState<string | null>(null);
  // A repository install's failure, kept apart from the manual-install message
  // so it is shown where the tagged button was pressed.
  const [installError, setInstallError] = useState<string | null>(null);
  // The tagged catalogue is fetched on every view, not only when its own filter
  // is picked. It is 649 packages the registry does not list, and the reference
  // project shows both together — hiding them behind a filter made the console
  // look like it had 157 plugins when the catalogue has over 700.
  const tagged = useQuery({
    queryKey: ['market-tagged'],
    queryFn: () => api.marketTagged(),
    retry: false,
    staleTime: 30 * 60_000,
  });
  const entries = market?.entries ?? [];
  const statsFor = (pkg: string) => stats?.packages[pkg];
  const installedFor = (pkg: string) => packages.filter(entry => entry.package === pkg);
  const activeFor = (pkg: string) => installedFor(pkg).find(entry => entry.active)
    ?? installedFor(pkg).find(entry => entry.status === 'enabled');
  const signedInFor = (pkg: string) => connections.some(conn =>
    conn.package_name === pkg
    && (!!conn.credential_ref || (conn.auth_kind !== 'none' && conn.status === 'ready')));
  const updateFor = (pkg: string) => {
    const entry = updates?.packages.find(item => item.package === pkg);
    return entry && handledUpdates[pkg] !== entry.latest_version ? entry : undefined;
  };

  const install = useMutation({
    mutationFn: async ({ entry, version, update }: { entry: MarketEntry; version?: string; update: boolean }) => {
      // An update names the version the update check reported. An install asks
      // npm/dist for it now: the weekly stats document is a cached snapshot and
      // can be older than the release the catalogue shows.
      const target = version
        ?? await api.marketPackageLatest(entry.package).then(result => result.version)
          .catch(() => statsFor(entry.package)?.version ?? '');
      if (!target) throw new ApiError(404, 'PACKAGE_UPDATE_UNAVAILABLE');
      await installAndEnable(entry.package, target, update ? { allowUnlisted: true } : undefined);
      return { entry, version: target, update };
    },
    onSuccess: ({ entry, version, update }) => {
      setNotice(t(update ? 'pluginsDiscoverUpdateDone' : 'pluginsDiscoverInstallDone', {
        name: entry.name, version: `v${version}`,
      }));
      if (update) {
        setHandledUpdates(current => ({ ...current, [entry.package]: version }));
      }
      onChanged();
    },
  });
  const enable = useMutation({
    mutationFn: (id: string) => api.enableMarketPackage(id),
    onSuccess: () => onChanged(),
  });
  // Installing a tagged entry goes through its repository spec, not npm: the
  // gateway resolves the commit itself and records it as the version.
  const taggedInstall = useMutation({
    mutationFn: async (plugin: TaggedPlugin) => {
      const pkg = await api.installMarketPackage(plugin.package, '', {
        allowUnlisted: true,
        spec: plugin.spec,
      });
      return { plugin, pkg };
    },
    onSuccess: ({ plugin, pkg }) => {
      setInstallError(null);
      setNotice(t('pluginsDiscoverTaggedInstalled', {
        name: plugin.package,
        version: `v${pkg.version}`,
      }));
      onChanged();
    },
    // A failed repository install has to say so. Without this the button just
    // stops spinning and nothing tells the operator the install did not happen.
    onError: error => {
      setNotice(null);
      setInstallError(error instanceof Error ? error.message : String(error));
    },
  });
  const manualInstall = useMutation({    mutationFn: async (packageName: string) => {
      const version = statsFor(packageName)?.version
        || (await api.marketPackageLatest(packageName)).version;
      // The explicit flag is the consent; install never enables the package.
      return api.installMarketPackage(packageName, version, { allowUnlisted: true });
    },
    onSuccess: data => {
      setManualSpec('');
      setNotice(t('discoverUnlistedInstalled', {
        package: data.package, version: data.version,
      }));
      onChanged();
    },
  });

  async function submitManual(event: React.FormEvent) {
    event.preventDefault();
    const spec = manualSpec.trim();
    if (!NPM_NAME.test(spec)) {
      setManualError(t('discoverManualInvalid'));
      return;
    }
    setManualError(null);
    if (!(await ask(t('discoverUnlistedConfirm', { package: spec })))) return;
    manualInstall.mutate(spec);
  }

  const summary = (entry: MarketEntry) => {
    const value = language === 'zh'
      ? entry.summary?.zh ?? entry.summary?.en
      : entry.summary?.en ?? entry.summary?.zh;
    return value ? sanitize(value) : '';
  };
  const byline = (entry: MarketEntry) => entry.community
    ? t('marketCommunity')
    : sanitize(statsFor(entry.package)?.publisher ?? '');
  const hotOf = (entry: MarketEntry) => statsFor(entry.package)?.weekly_downloads ?? 0;
  const nameOrder = (a: MarketEntry, b: MarketEntry) => a.name.localeCompare(b.name, language === 'zh' ? 'zh-CN' : 'en');
  const hotOrder = (a: MarketEntry, b: MarketEntry) => hotOf(b) - hotOf(a) || nameOrder(a, b);

  const needle = search.trim().toLocaleLowerCase();
  const taggedPlugins = useMemo(() => {
    const listed = new Set(entries.map(entry => entry.package));
    return (tagged.data?.plugins ?? [])
      .filter(plugin => !listed.has(plugin.package))
      .sort((a, b) => sort === 'name'
        ? (a.package || a.repo || '').localeCompare(b.package || b.repo || '')
        : (b.stars ?? 0) - (a.stars ?? 0));
  }, [entries, tagged.data, sort]);
  const base = useMemo(() => entries.filter(entry => {
    if (origin === 'github') return false;
    if (origin === 'community' && !entry.community) return false;
    if (origin === 'third' && entry.community) return false;
    const needle = search.trim().toLocaleLowerCase();
    if (!needle) return true;
    return [entry.name, entry.package, ...entry.providers, entry.summary?.en ?? '', entry.summary?.zh ?? '']
      .join(' ').toLocaleLowerCase().includes(needle);
  }), [entries, origin, search]);

  // Both catalogues, one list. A tagged repository goes on the shelf its
  // declared kind names, exactly as the curated catalogue does — the reference
  // project has no separate "GitHub" section either.
  const allItems: DiscoverItem[] = [
    ...base.map(entry => ({ source: 'registry' as const, entry, category: entry.category })),
    // "Community"/"third-party" are about the curated catalogue; "GitHub" is the
    // tagged one; "all" is both.
    ...(origin === 'community' || origin === 'third'
      ? []
      : taggedPlugins
          .filter(plugin => itemMatches(
            { source: 'github', plugin, category: taggedCategory(plugin) }, needle))
          .map(plugin => ({ source: 'github' as const, plugin, category: taggedCategory(plugin) }))),
  ];
  const kinds = KIND_ORDER.filter(value => allItems.some(item => item.category === value));
  const countFor = (value: string) =>
    allItems.filter(item => !value || item.category === value).length;

  // Both catalogues feed these, so the filter chips and counts describe what is
  // actually on the page. They are computed after `allItems` below; these
  // placeholders are replaced there.
  const ranked = (list: MarketEntry[]) => [...list].sort(sort === 'name' ? nameOrder : hotOrder);
  const downloaded = [...entries].filter(entry => hotOf(entry) > 0).sort(hotOrder);
  const replaces = entries.filter(entry => replacesOf(entry).length > 0);
  const day = Math.floor(Date.now() / 86_400_000);
  const pickPool = downloaded.length ? downloaded.slice(0, 7) : entries.filter(entry => entry.community);
  const pick = pickPool.length ? pickPool[day % pickPool.length] : entries[0];

  const action = (entry: MarketEntry, testid = false) => {
    const active = activeFor(entry.package);
    const update = updateFor(entry.package);
    const busy = install.isPending && install.variables?.entry.package === entry.package;
    if (entry.withdrawn) {
      return <button type="button" className="button button-small" disabled>{t('marketWithdrawn')}</button>;
    }
    if (update?.update_available && update.latest_version) {
      return <button type="button" className="button button-small button-primary"
        data-testid={testid ? `discover-update-${entry.package}` : undefined} disabled={busy}
        onClick={event => { event.stopPropagation(); install.mutate({ entry, version: update.latest_version!, update: true }); }}>
        <RefreshCw size={12} className={busy ? 'spin' : undefined} />
        {t('pluginsDiscoverUpdate', { v: update.latest_version })}
      </button>;
    }
    if (active) {
      // A tools/page/middleware plugin has no account: its installed state is
      // the finished state. Only a provider plugin can ask for a sign-in.
      if (entry.category !== 'provider' && !entry.providers.length) {
        return <span className="discover-done" data-testid={testid ? `discover-installed-${entry.package}` : undefined}>
          <Check size={12} />{t('pluginsDiscoverInstalled')}
        </span>;
      }
      if (!signedInFor(entry.package)) {
        return <button type="button" className="button button-small"
          data-testid={testid ? `discover-signin-${entry.package}` : undefined}
          onClick={event => { event.stopPropagation(); onManage(entry.package); }}>
          {t('pluginsDiscoverSignIn')}
        </button>;
      }
      return <span className="discover-done" data-testid={testid ? `discover-installed-${entry.package}` : undefined}>
        <Check size={12} />{t('pluginsDiscoverSignedIn')}
      </span>;
    }
    if (installedFor(entry.package).length) {
      const inactive = installedFor(entry.package)[0];
      return <button type="button" className="button button-small"
        disabled={enable.isPending}
        onClick={event => { event.stopPropagation(); enable.mutate(inactive.id); }}>
        {t('marketEnable')}
      </button>;
    }
    return <button type="button" className="button button-small button-primary"
      data-testid={testid ? `discover-install-${entry.package}` : undefined} disabled={busy || !entry.supported}
      onClick={event => { event.stopPropagation(); install.mutate({ entry, update: false }); }}>
      <Download size={12} />{t(busy ? 'discoverInstalling' : 'discoverInstall')}
    </button>;
  };

  const card = (entry: MarketEntry) => {
    const stat = statsFor(entry.package);
    const active = activeFor(entry.package);
    const update = updateFor(entry.package);
    return <article className="discover-card" key={entry.package}
      data-testid={`market-entry-${entry.package}`} tabIndex={0} role="button"
      onClick={() => setDetail(entry)}
      onKeyDown={event => {
        if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); setDetail(entry); }
      }}>
      <div className="discover-card-head">
        <PluginLogo entry={entry} />
        <div className="discover-card-who">
          <strong>{sanitize(entry.name)}</strong>
          <span className="discover-byline">
            {entry.community && <><Store size={11} />{t('marketCommunity')}</>}
            {!entry.community && <>{byline(entry) || sanitize(entry.package)}</>}
          </span>
        </div>
        {action(entry, true)}
      </div>
      <p className="discover-summary">{summary(entry) || '—'}</p>
      <div className="discover-meta">
        <span className="discover-chip">{t(kindLabel(entry.category))}</span>
        {!!hotOf(entry) && <span className="discover-chip">
          <Download size={11} />{t('pluginsDiscoverDownloads', { n: downloadText(hotOf(entry)) ?? '' })}
        </span>}
        {(stat?.version || active?.version) && <span className="discover-chip mono">
          v{active?.version ?? stat?.version}
          {update?.update_available && update.latest_version ? ` → v${update.latest_version}` : ''}
        </span>}
        {replacesOf(entry).length > 0 && <span className="discover-chip accent">
          <Tag size={11} />{t('pluginsDiscoverReplaces')}
        </span>}
        {entry.withdrawn && <Badge tone="bad">{t('marketWithdrawn')}</Badge>}
        {signedInFor(entry.package) && <span className="discover-chip good">
          <Check size={11} />{t('pluginsDiscoverSignedIn')}
        </span>}
      </div>
    </article>;
  };

  /** A tagged repository's card: same shape, different source chip. */
  const taggedCard = (plugin: TaggedPlugin) => <article className="discover-card tagged"
    key={plugin.spec} data-testid={`tagged-${plugin.spec}`} tabIndex={0} role="button"
    onClick={() => setTaggedDetail(plugin)}
    onKeyDown={event => {
      if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); setTaggedDetail(plugin); }
    }}>
    <div className="discover-card-head">
      <TaggedLogo plugin={plugin} size={34} />
      <div className="discover-card-who">
        <strong>{sanitize(plugin.package || plugin.repo || plugin.spec)}</strong>
        <span className="discover-byline">{sanitize(plugin.owner ?? '')}{plugin.repo ? ` · ${sanitize(plugin.repo)}` : ''}</span>
      </div>
      {activeFor(plugin.package)
        ? <span className="discover-done" data-testid={`tagged-enabled-${plugin.package}`}>
            <Check size={12} />{t('pluginsDiscoverEnabled')}
          </span>
        : installedFor(plugin.package).length
        ? <button type="button" className="button button-small"
            disabled={enable.isPending}
            data-testid={`tagged-enable-${plugin.package}`}
            onClick={event => { event.stopPropagation(); enable.mutate(installedFor(plugin.package)[0].id); }}>
            {t('marketEnable')}
          </button>
        : <button type="button" className="button button-small button-primary"
            disabled={taggedInstall.isPending && taggedInstall.variables?.spec === plugin.spec}
            data-testid={`tagged-install-${plugin.package}`}
            title={t('pluginsDiscoverTaggedInstallHint')}
            onClick={event => { event.stopPropagation(); taggedInstall.mutate(plugin); }}>
            <Download size={12} />
            {t(taggedInstall.isPending && taggedInstall.variables?.spec === plugin.spec
              ? 'discoverInstalling'
              : 'discoverInstall')}
          </button>}
    </div>
    {plugin.description && <p className="discover-summary">{sanitize(plugin.description)}</p>}
    <div className="discover-meta">
      <span className="discover-chip"><Tag size={11} />GitHub</span>
      <span className="discover-chip"><Tag size={11} />{t('pluginUnreviewed')}</span>
      {!!plugin.stars && <span className="discover-chip">{t('pluginsDiscoverStars', { n: plugin.stars })}</span>}
      {/* The version an install would take, when it is known: either the
          installed commit or npm/dist latest. A repository on neither has none
          until it is installed. */}
      {(() => {
        const version = installedFor(plugin.package)[0]?.version
          ?? statsFor(plugin.package)?.version
          ?? resolvedVersions[plugin.spec];
        return version ? <span className="discover-chip mono">v{sanitize(version)}</span> : null;
      })()}
      <span className="discover-chip">{t(kindLabel(taggedCategory(plugin)))}</span>
    </div>
  </article>;

  /** Render one item, whichever catalogue it came from. */
  const renderItem = (item: DiscoverItem) =>
    item.source === 'registry' ? card(item.entry) : taggedCard(item.plugin);



  const shelfFor = (value: string) => allItems
    .filter(item => !value || item.category === value)
    .sort((a, b) => sort === 'name'
      ? itemName(a).localeCompare(itemName(b), language === 'zh' ? 'zh-CN' : 'en')
      : itemHot(b, hotOf) - itemHot(a, hotOf) || itemName(a).localeCompare(itemName(b)));
  const filtersActive = !!search.trim() || !!kind || origin !== 'all';

  // No catalogue object yet: show the market query's own failure instead of a
  // spinner that never ends, and do not also draw "0 plugins".
  if (!market) {
    return marketError
      ? <div className="stack discover"><ErrorNotice error={marketError} retry={onRefresh} /></div>
      : <div className="stack discover"><Loading /></div>;
  }
  if (!market.configured) {
    return <div className="stack discover">
      <p className="notice" data-testid="discover-not-configured">{t('marketNotConfigured')}</p>
    </div>;
  }
  // No cached copy and no tagged entries: the only honest state is why and a
  // retry. A refresh failure is already shown by the parent; do not stack a
  // second empty state under it.
  if (!entries.length && !allItems.length) {
    return marketError
      ? <div className="stack discover" />
      : <div className="stack discover" data-testid="discover-no-catalogue">
        <p className="hint">{market.never_fetched ? t('marketNeverFetched') : t('marketEmptyDesc')}</p>
        <div className="actions">
          <button type="button" className="button button-small" onClick={onRefresh} disabled={refreshing}>
            <RefreshCw size={13} className={refreshing ? 'spin' : undefined} />
            {t(refreshing ? 'working' : 'pluginsDiscoverRefresh')}
          </button>
        </div>
      </div>;
  }

  return <div className="stack discover">
    <div className="discover-head">
      <div className="actions">
        <button type="button" className="button button-small" data-testid="discover-refresh"
          onClick={onRefresh} disabled={refreshing || !market?.configured}>
          <RefreshCw size={13} className={refreshing ? 'spin' : undefined} />
          {t(refreshing ? 'working' : 'pluginsDiscoverRefresh')}
        </button>
      </div>
    </div>
    {market.fetched_at && <p className="hint" data-testid="discover-freshness">
      {t('pluginsDiscoverFresh', { time: formatDate(market.fetched_at, language, t('unknown')) })}
      {stats?.available && ` · ${t('pluginsDiscoverNoStats')}`}
    </p>}
    {market.stale && market.fetched_at && <p className="hint" data-testid="discover-stale">
      {t('marketStale', { time: formatDate(market.fetched_at, language, t('unknown')) })}
    </p>}
    {!entries.length && <p className="hint" data-testid="discover-registry-unavailable">
      {t('marketNeverFetched')}
    </p>}
    {notice && <p className="notice" role="status" data-testid="discover-notice">{notice}</p>}
    {/* An install that failed says why, here, where the button was pressed. */}
    {installError && <p className="notice notice-error" role="alert" data-testid="discover-install-error">{installError}</p>}
    {install.error && <ErrorNotice error={install.error} />}
    {enable.error && <ErrorNotice error={enable.error} />}

    <div className="discover-bar">
      <label className="search-field discover-search">
        <Search size={16} />
        <input aria-label={t('pluginsDiscoverSearch')} placeholder={t('pluginsDiscoverSearch')}
          value={search} onChange={event => setSearch(event.target.value)} data-testid="discover-search" />
      </label>
      <select aria-label={t('pluginsDiscoverSourceAll')} value={origin}
        onChange={event => setOrigin(event.target.value as typeof origin)}>
        <option value="all">{t('pluginsDiscoverSourceAll')}</option>
        <option value="community">{t('pluginsDiscoverSourceCommunity')}</option>
        <option value="third">{t('pluginsDiscoverSourceThird')}</option>
        <option value="github">{t('pluginsDiscoverSourceGithub')}</option>
      </select>
      <select aria-label={t('pluginsDiscoverSort')} value={sort}
        onChange={event => setSort(event.target.value as typeof sort)}>
        <option value="hot">{t('pluginsDiscoverSortHot')}</option>
        <option value="name">{t('pluginsDiscoverSortName')}</option>
      </select>
    </div>

    <div className="discover-kinds" role="group" aria-label={t('marketCategory')}>
      <button type="button" className={`button button-small${kind === '' ? ' button-primary' : ''}`}
        onClick={() => setKind('')} data-testid="discover-kind-all">
        {t('pluginsDiscoverAllKinds')}<em>{allItems.length}</em>
      </button>
      {kinds.map(value => <button key={value} type="button"
        className={`button button-small${kind === value ? ' button-primary' : ''}`}
        onClick={() => setKind(value)} data-testid={`discover-kind-${value}`}>
        {t(kindLabel(value))}<em>{countFor(value)}</em>
      </button>)}
    </div>

    {origin !== 'github' && !search.trim() && !kind && entries.length > 0 && <section className="discover-recs">
      <div className="discover-rec-head">
        <h2>{t('pluginsDiscoverToday')}{pick ? '' : ''}</h2>
        <span>{new Date().toLocaleDateString(language === 'zh' ? 'zh-CN' : 'en', { month: 'long', day: 'numeric' })}</span>
      </div>
      <div className="discover-rec-grid">
        {pick && <article className="discover-hero" data-testid={`discover-hero-${pick.package}`}
          tabIndex={0} role="button" onClick={() => setDetail(pick)}>
          <div className="discover-hero-top">
            <PluginLogo entry={pick} size={46} />
            <div className="discover-card-who">
              <strong>{sanitize(pick.name)}</strong>
              <span className="discover-byline">
                {pick.community ? <><Store size={11} />{t('marketCommunity')}</> : byline(pick)}
              </span>
            </div>
            {action(pick)}
          </div>
          <p className="discover-summary">{summary(pick) || '—'}</p>
          <div className="discover-hero-stats">
            <div><b>{t(kindLabel(pick.category))}</b><span>{t('discoverKindLabel')}</span></div>
            {!!hotOf(pick) && <div><b>{downloadText(hotOf(pick))}</b><span>{t('pluginsDiscoverMostDownloadedNote')}</span></div>}
            {statsFor(pick.package)?.version && <div><b>v{statsFor(pick.package)?.version}</b><span>{t('discoverVersionLabel')}</span></div>}
          </div>
        </article>}
        <div className="discover-rank" data-testid="discover-most-downloaded">
          <div className="discover-rank-head">
            <b>{downloaded.length ? t('pluginsDiscoverMostDownloaded') : t('pluginsDiscoverCommunityPick')}</b>
            <span>{t(downloaded.length ? 'pluginsDiscoverMostDownloadedNote' : 'pluginsDiscoverCommunityPickNote')}</span>
          </div>
          {(downloaded.length ? downloaded : ranked(entries)).slice(0, 5).map((entry, index) =>
            <div className="discover-rank-row" key={entry.package} role="button" tabIndex={0}
              onClick={() => setDetail(entry)} data-testid={`discover-rank-${entry.package}`}
              onKeyDown={event => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); setDetail(entry); } }}>
              <span className="discover-rank-no">{index + 1}</span>
              <PluginLogo entry={entry} size={24} />
              <span className="discover-rank-who">
                <b>{sanitize(entry.name)}</b>
                <small>
                  {t(kindLabel(entry.category))}
                  {hotOf(entry) ? ` · ${t('pluginsDiscoverDownloads', { n: downloadText(hotOf(entry)) ?? '' })}` : ''}
                </small>
              </span>
              {action(entry)}
            </div>)}
        </div>
        <div className="discover-rank" data-testid="discover-replaces">
          <div className="discover-rank-head">
            <b>{t('pluginsDiscoverReplaces')}</b>
            <span>{t('pluginsDiscoverReplacesNote')}</span>
          </div>
          {replaces.slice(0, 5).map((entry, index) =>
            <div className="discover-rank-row" key={entry.package} role="button" tabIndex={0}
              onClick={() => setDetail(entry)} data-testid={`discover-replaces-${entry.package}`}
              onKeyDown={event => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); setDetail(entry); } }}>
              <span className="discover-rank-no">{index + 1}</span>
              <PluginLogo entry={entry} size={24} />
              <span className="discover-rank-who">
                <b>{sanitize(entry.name)}</b>
                <small>{replacesOf(entry).map(sanitize).join(' · ')}</small>
              </span>
              {action(entry)}
            </div>)}
        </div>
      </div>
    </section>}


    {!allItems.length
      ? <div className="stack" data-testid="discover-empty">
        <p className="hint">{filtersActive ? t('pluginsDiscoverEmpty') : t('marketEmpty')}</p>
        {filtersActive && <button type="button" className="button button-small"
          onClick={() => { setSearch(''); setKind(''); setOrigin('all'); }}>
          {t('clearFilter')}
        </button>}
      </div>
      : <>
        <p className="hint" role="status" data-testid="discover-results">
          {t('pluginsDiscoverResults', { shown: allItems.length, total: allItems.length })}
        </p>
        {kind
          ? <div className="discover-grid">{shelfFor(kind).map(renderItem)}</div>
          : kinds.map(value => {
            const shelf = shelfFor(value);
            // Each shelf shows six, so the header has to say how many there are
            // and offer the rest as a button. A bare number next to the title
            // read as "this is all of them".
            return <section className="discover-shelf" key={value} data-testid={`discover-shelf-${value}`}>
              <div className="discover-shelf-head">
                <h3>{t(kindLabel(value))}<em>{shelf.length}</em></h3>
                {shelf.length > SHELF_ROWS && <button type="button" className="button button-small"
                  data-testid={`discover-see-all-${value}`}
                  onClick={() => setKind(value)}>
                  {t('pluginsDiscoverSeeAllCount', { shown: SHELF_ROWS, total: shelf.length })}<ArrowRight size={12} />
                </button>}
              </div>
              <div className="discover-grid">{shelf.slice(0, SHELF_ROWS).map(renderItem)}</div>
            </section>;
          })}
      </>}

    {/* The tagged catalogue can be slow or briefly unavailable; that is worth
        saying once, below the shelves, rather than as a section of its own. */}
    {tagged.isPending && <p className="hint" role="status">{t('loading')}</p>}
    {tagged.error && <ErrorNotice error={tagged.error} retry={() => { void tagged.refetch(); }} />}
    {tagged.data?.error && <p className="hint" data-testid="tagged-stale">
      {t('pluginsDiscoverTaggedStale', { reason: tagged.data.error })}
    </p>}

    <form className="discover-manual" data-testid="discover-manual" onSubmit={submitManual}>
      <div>
        <strong>{t('discoverManualTitle')}</strong>
        <p className="hint">{t('discoverManualHint')}</p>
      </div>
      <div className="actions">
        <input aria-label={t('discoverManualPlaceholder')} placeholder={t('discoverManualPlaceholder')}
          value={manualSpec} onChange={event => setManualSpec(event.target.value)}
          spellCheck={false} autoComplete="off" />
        <button type="submit" className="button button-small button-primary"
          disabled={manualInstall.isPending || !manualSpec.trim()}>
          <Download size={12} />{t(manualInstall.isPending ? 'working' : 'discoverManualInstall')}
        </button>
      </div>
      {manualError && <p className="hint hint-warn" role="alert">{manualError}</p>}
      {manualInstall.error && <ErrorNotice error={manualInstall.error} />}
    </form>

    {detail && <DiscoverDetail entry={detail}
      installed={installedFor(detail.package)}
      stat={statsFor(detail.package)} action={action(detail)}
      onManage={() => { setDetail(null); onManage(detail.package); }}
      onClose={() => setDetail(null)} />}
    {taggedDetail && <TaggedDetail plugin={taggedDetail}
      installed={installedFor(taggedDetail.package)}
      enablePending={enable.isPending}
      onInstall={() => taggedInstall.mutate(taggedDetail)}
      installing={taggedInstall.isPending && taggedInstall.variables?.spec === taggedDetail.spec}
      onEnable={() => enable.mutate(installedFor(taggedDetail.package)[0].id)}
      onManage={() => { setTaggedDetail(null); onManage(taggedDetail.package); }}
      onResolved={version => setResolvedVersions(current =>
        current[taggedDetail.spec] === version ? current : { ...current, [taggedDetail.spec]: version })}
      onClose={() => setTaggedDetail(null)} />}
    {dialog}
  </div>;
}

/**
 * A tagged repository's preview.
 *
 * The version is resolved the same way an install resolves it: `latest` asks npm
 * first and falls back to the community dist branch. A repository that is on
 * neither has no version until it is installed, and then its version is the
 * commit — that is said plainly rather than shown as "unknown".
 */
function TaggedDetail({
  plugin, installed, onInstall, installing, onEnable, enablePending, onManage, onClose, onResolved,
}: {
  plugin: TaggedPlugin;
  installed: InstalledPackage[];
  onInstall: () => void;
  installing: boolean;
  onEnable: () => void;
  enablePending: boolean;
  onManage: () => void;
  onClose: () => void;
  /** Told the resolved version so the card can show it. */
  onResolved: (version: string) => void;
}) {
  const { t } = usePreferences();
  const latest = useQuery({
    queryKey: ['market-latest', plugin.package],
    queryFn: () => api.marketPackageLatest(plugin.package),
    retry: false,
    staleTime: 30 * 60_000,
  });
  const active = installed.find(pkg => pkg.active) ?? installed[0];
  const installedVersion = active?.version;
  const resolved = latest.data?.version;
  useEffect(() => {
    if (resolved) onResolved(resolved);
  }, [resolved, onResolved]);
  const resolveError = latest.error;
  return <Drawer title={sanitize(plugin.package || plugin.repo || plugin.spec)} onClose={onClose} testId="tagged-detail">
    <div className="stack">
      <div className="discover-detail-head">
        <TaggedLogo plugin={plugin} size={46} />
        <div>
          <strong>{sanitize(plugin.package || plugin.repo || plugin.spec)}</strong>
          <p className="hint"><code>{sanitize(plugin.spec)}</code></p>
        </div>
      </div>
      {plugin.description && <p>{sanitize(plugin.description)}</p>}
      <dl className="module-facts">
        <div><dt>{t('marketCategory')}</dt><dd>{t(kindLabel(taggedCategory(plugin)))}</dd></div>
        <div><dt>{t('pluginsDiscoverSource')}</dt><dd>GitHub · <code>{sanitize(plugin.repo ?? plugin.spec)}</code></dd></div>
        {!!plugin.stars && <div><dt>{t('pluginsDiscoverStarsLabel')}</dt><dd>{plugin.stars}</dd></div>}
        {plugin.license && <div><dt>License</dt><dd>{sanitize(plugin.license)}</dd></div>}
        {plugin.pushed && <div><dt>{t('pluginsDiscoverPushed')}</dt><dd>{sanitize(plugin.pushed.slice(0, 10))}</dd></div>}
        {/* The version an install would take right now. */}
        <div>
          <dt>{t('marketVersionLabel')}</dt>
          <dd>
            {installedVersion
              ? <><code>v{sanitize(installedVersion)}</code>{active?.active && <Badge tone="good">{t('marketActiveVersion')}</Badge>}</>
              : latest.isPending
                ? t('loading')
                : latest.data?.version
                  ? <><code>v{sanitize(latest.data.version)}</code>
                      <span className="hint">{t(latest.data.source === 'dist' ? 'pluginsDiscoverVersionDist' : 'pluginsDiscoverVersionNpm')}</span></>
                  : <span className="hint">{resolveError ? t('pluginsDiscoverVersionRepo') : t('pluginsDiscoverVersionRepo')}</span>}
          </dd>
        </div>
      </dl>
      {!installedVersion && <p className="hint">{t('pluginsDiscoverTaggedInstallHint')}</p>}
      {!!installed.length && <section className="stack">
        <h3>{t('pluginsInstalledVersions')}</h3>
        {installed.map(pkg => <div className="model-row" key={pkg.id}>
          <code>v{sanitize(pkg.version)}</code>
          <Badge tone={pkg.status === 'enabled' ? 'good' : 'neutral'}>
            {t(pkg.status === 'enabled' ? 'marketStatusEnabled' : pkg.status === 'disabled' ? 'marketStatusDisabled' : 'marketStatusInstalled')}
          </Badge>
          {pkg.active && <Badge tone="accent">{t('marketActiveVersion')}</Badge>}
        </div>)}
      </section>}
      <div className="actions">
        {installed.length
          ? <button type="button" className="button button-small" disabled={enablePending || !!active?.active} onClick={onEnable}>
              {t(active?.active ? 'pluginsDiscoverEnabled' : 'marketEnable')}
            </button>
          : <button type="button" className="button button-small button-primary"
              disabled={installing} onClick={onInstall}>
              <Download size={12} />{t(installing ? 'discoverInstalling' : 'discoverInstall')}
            </button>}
        {!!installed.length && <button type="button" className="button button-small" onClick={onManage}>
          {t('pluginsDiscoverManage')}
        </button>}
        <button type="button" className="button button-small" onClick={onClose}>{t('close')}</button>
      </div>
    </div>
  </Drawer>;
}

function DiscoverDetail({
  entry, installed, stat, action, onManage, onClose,
}: {
  entry: MarketEntry;
  installed: InstalledPackage[];
  stat: MarketStats['packages'][string] | undefined;
  action: ReactNode;
  onManage: () => void;
  onClose: () => void;
}) {
  const { t, language } = usePreferences();
  const summary = language === 'zh'
    ? entry.summary?.zh ?? entry.summary?.en
    : entry.summary?.en ?? entry.summary?.zh;
  return <Drawer title={sanitize(entry.name)} onClose={onClose} testId="discover-detail">
    <div className="stack">
      <div className="discover-detail-head">
        <PluginLogo entry={entry} size={46} />
        <div>
          <strong>{sanitize(entry.name)}</strong>
          <p className="hint"><code>{sanitize(entry.package)}</code></p>
        </div>
      </div>
      {summary && <p>{sanitize(summary)}</p>}
      <dl className="module-facts">
        <div><dt>{t('marketCategory')}</dt><dd>{t(kindLabel(entry.category))}</dd></div>
        {entry.providers.length > 0 && <div><dt>{t('marketProviders')}</dt><dd>{entry.providers.map(sanitize).join(' · ')}</dd></div>}
        {entry.license && <div><dt>License</dt><dd>{sanitize(entry.license)}</dd></div>}
        {replacesOf(entry).length > 0 && <div><dt>{t('pluginsDiscoverReplaces')}</dt><dd>{replacesOf(entry).map(sanitize).join(' · ')}</dd></div>}
        {stat?.version && <div><dt>{t('marketVersionLabel')}</dt><dd>v{sanitize(stat.version)}</dd></div>}
        {!!stat?.weekly_downloads && <div><dt>{t('pluginsDiscoverMostDownloaded')}</dt><dd>{t('pluginsDiscoverDownloads', { n: downloadText(stat.weekly_downloads) ?? '' })}</dd></div>}
        {stat?.publisher && <div><dt>npm</dt><dd>{sanitize(stat.publisher)}</dd></div>}
      </dl>
      {entry.withdrawn && <p className="hint hint-warn">{t('marketWithdrawnHint')}</p>}
      {installed.length > 0 && <section className="stack">
        <h3>{t('pluginsInstalledVersions')}</h3>
        {installed.map(pkg => <div className="model-row" key={pkg.id}>
          <code>v{sanitize(pkg.version)}</code>
          <Badge tone={pkg.status === 'enabled' ? 'good' : 'neutral'}>
            {t(pkg.status === 'enabled' ? 'marketStatusEnabled' : pkg.status === 'disabled' ? 'marketStatusDisabled' : 'marketStatusInstalled')}
          </Badge>
          {pkg.active && <Badge tone="accent">{t('marketActiveVersion')}</Badge>}
        </div>)}
      </section>}
      <div className="actions">{action}
        {installed.length > 0 && <button type="button" className="button button-small" onClick={onManage}>
          {t('pluginsDiscoverManage')}
        </button>}
        <button type="button" className="button button-small" onClick={onClose}>{t('close')}</button>
      </div>
      <p className="hint">{t('pluginsInstalledLoginHint')}</p>
    </div>
  </Drawer>;
}
