import { useEffect, useMemo, useRef, useState } from 'react';
import { ChevronRight, Search } from 'lucide-react';
import type { Provider, ProviderGroup } from '../../lib/types';
import { usePreferences } from '../../components/Preferences';
import { Badge, EmptyState } from '../../components/UI';
import { Drawer } from '../../components/Drawer';
import { GROUP_HINT, GROUP_LABEL, LOGIN_LABEL, PROVIDER_GROUPS, groupOf, loginIsDriven } from '../../lib/providers';
import { pluginText } from '../../lib/pluginFields';
import { sanitize } from '../../lib/format';

/**
 * The one place a new source is created.
 *
 * The page used to show all 157 platforms *and* a "add source" button that opened
 * a generic form with every field in it. Two problems at once:
 *
 *   * the platform list and the button were two answers to the same question, and
 *     the form asked a third time by offering its own platform dropdown;
 *   * the form looked identical for a keyless lane, a keyed API and a
 *     device-code platform, so two thirds of its fields were wrong for any given
 *     platform.
 *
 * Here the choice is a sequence — category, then platform — and what the operator
 * has to supply afterwards comes from the platform itself.
 */
/** Platforms listed per category before offering the rest. */
const PLATFORMS_PER_PAGE = 12;

export interface AddSourceDrawerProps {
  providers: Provider[];
  /** How many sources already came from each platform. */
  linked: Map<string, number>;
  onPick: (provider: Provider) => void;
  /** The "no known platform" path: an endpoint the catalogue does not list. */
  onCustom: () => void;
  onClose: () => void;
}

export function AddSourceDrawer({ providers, linked, onPick, onCustom, onClose }: AddSourceDrawerProps) {
  const { t, language } = usePreferences();
  const [needle, setNeedle] = useState('');
  const [group, setGroup] = useState<ProviderGroup | null>(null);
  const lower = needle.trim().toLowerCase();

  const matched = useMemo(() => providers.filter(provider => !lower
    || provider.id.toLowerCase().includes(lower)
    || provider.name.default.toLowerCase().includes(lower)
    || (provider.name.translations?.[language === 'zh' ? 'zh-CN' : 'en'] ?? '').toLowerCase().includes(lower)), [providers, lower, language]);

  // `custom` is not a catalogue group: it is the "endpoint the catalogue does not
  // list" path, which has its own entry at the bottom of the rail. Rendering it
  // from the group list as well produced two rows with the same label, and the
  // generated one did nothing when clicked (its member list is always empty).
  const byGroup = useMemo(() => PROVIDER_GROUPS
    .filter(entry => entry !== 'custom')
    .map(entry => ({
      group: entry,
      items: matched.filter(provider => groupOf(provider) === entry),
    })), [matched]);

  // A search overrides the category choice: if the operator typed a name, showing
  // "no matches" while the platform sits in another category would be a lie.
  const active = useMemo<ProviderGroup>(() => {
    if (lower.length > 0) {
      const hit = byGroup.find(entry => entry.items.length > 0);
      if (hit) return hit.group;
    }
    if (group) return group;
    return byGroup.find(entry => entry.items.length > 0)?.group ?? 'official';
  }, [byGroup, group, lower]);

  // While searching, the list is every match regardless of category.
  //
  // Filtering by the auto-selected category hid real matches: typing "MiniMax"
  // showed only the two official entries and silently dropped the `minimax`
  // client-relay platform, because it sits in a category the strip had not
  // switched to. A search promises "these are the platforms matching what you
  // typed"; a category is what you browse when you have not typed anything.
  const items = lower.length > 0
    ? matched
    : byGroup.find(entry => entry.group === active)?.items ?? [];
  // The largest category holds 90 platforms. An unbounded list inside a drawer is
  // the same "everything at once" problem the drawer was meant to solve, just in a
  // narrower column, so it is bounded and the search box is the way to the rest.
  const [showAll, setShowAll] = useState(false);
  const strip = useRef<HTMLElement>(null);
  const shown = showAll || lower.length > 0 ? items : items.slice(0, PLATFORMS_PER_PAGE);
  const hidden = items.length - shown.length;

  // Same `Drawer` shell as the form it leads to: Escape, focus trap and scroll lock
  // live in one place instead of being re-implemented per panel.
  /**
   * Keep the selected chip visible.
   *
   * On a phone the strip scrolls sideways, and a category picked from a scrolled
   * position stayed off-screen: the list showed one category's platforms while the
   * strip appeared to have a different one selected, which reads as a wrong
   * selection rather than a scrolled one. Only `inline: 'nearest'` is used, so a
   * already-visible chip does not move and the strip does not jump on every render.
   */
  useEffect(() => {
    const node = strip.current?.querySelector<HTMLElement>('[aria-current="true"]');
    // Guarded: jsdom does not implement scrollIntoView, and a throw here would take
    // the whole drawer down in tests for a purely visual concern.
    node?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
  }, [active]);

  return <Drawer title={t('addSource')} onClose={onClose} wide testId="add-source-drawer">
      <p className="hint">{t('addSourceDrawerHint')}</p>

      <label className="search-field">
        <Search size={16} />
        {/* A distinct name from the page-level source search. Both used to carry the
            same `aria-label`, so the two inputs were indistinguishable to a screen
            reader — and a script locating "the search box" silently drove the one
            behind the modal instead of this one. */}
        <input data-testid="drawer-search" aria-label={t('searchCatalogue')} placeholder={t('searchSources')} value={needle} onChange={event => setNeedle(event.target.value)} />
      </label>

      <div className="drawer-body">
        {/* Step one: the category. A charity relay needs a key and a free lane
            needs nothing, so the category is what tells the operator what they
            are about to be asked for. */}
        <nav className="drawer-groups" aria-label={t('providerCategories')} ref={strip}>
          {byGroup.map(({ group: entry, items: groupItems }) => <button
            key={entry}
            type="button"
            className={`drawer-group${entry === active ? ' active' : ''}`}
            aria-current={entry === active ? 'true' : undefined}
            data-testid={`drawer-group-${entry}`}
            onClick={() => { setGroup(entry); setNeedle(''); setShowAll(false); }}
          >
            <span className="drawer-group-label">
              <strong>{t(GROUP_LABEL[entry])}</strong>
              <span className="hint">{t(GROUP_HINT[entry])}</span>
            </span>
            <span className="drawer-group-count">
              <Badge tone="neutral">{groupItems.length}</Badge>
              <ChevronRight size={14} aria-hidden="true" />
            </span>
          </button>)}
        </nav>

        {/* Step two: the platform inside that category. Each row states what will
            happen next, because that is the part the operator cannot infer from a
            name. */}
        <div className="drawer-items">
          {!items.length
            ? <EmptyState title={t('noProviderMatches')} />
            : <div className="drawer-list" role="list">
              {shown.map(provider => {
                const count = linked.get(provider.id) ?? 0;
                const driven = loginIsDriven(provider.login);
                return <button
                  key={provider.id}
                  type="button"
                  className="drawer-item"
                  role="listitem"
                  data-testid={`drawer-provider-${provider.id}`}
                  onClick={() => onPick(provider)}
                >
                  <span className="drawer-item-name">
                    <strong>{pluginText(provider.name, language, provider.id)}</strong>
                    <code>{sanitize(provider.id)}</code>
                  </span>
                  <span className="drawer-item-meta">
                    {/* A search result can come from any category, so it says which
                        one — otherwise the mixed list has no context at all. */}
                    {lower.length > 0 && <Badge tone="neutral">{t(GROUP_LABEL[groupOf(provider)])}</Badge>}
                    {count > 0 && <Badge tone="accent">{t('providerLinkedCount', { count })}</Badge>}
                    {/* A platform whose own authorization endpoint refuses this flow
                        says so here: a badge that promises "device login" and then
                        fails on click is worse than no badge at all. */}
                    {provider.login_refused
                      ? <Badge tone="warning">{t('loginRefusedBadge')}</Badge>
                      : <Badge tone={provider.login === 'none' ? 'neutral' : driven ? 'good' : 'warning'}>
                        {t(LOGIN_LABEL[provider.login])}
                      </Badge>}
                  </span>
                </button>;
              })}
              {hidden > 0 && <div className="catalogue-more">
                <button className="button button-small" data-testid="drawer-show-all" onClick={() => setShowAll(true)}>
                  {t('catalogueShowAll', { hidden, total: items.length })}
                </button>
              </div>}
            </div>}
        </div>
      </div>
      {/* The escape hatch: an alternative to picking a platform, not a filter over
          them, so it sits outside the category strip and outside the scrolling list.
          As a chip in the strip it was wrong twice — clicking it left the list
          entirely, and on a phone the strip scrolls sideways so the only way to add
          an unlisted endpoint was usually off-screen. Inside the list it needed
          scrolling past every platform to reach. Here it is always the last thing in
          view. */}
      <button type="button" className="drawer-custom-row" data-testid="drawer-custom" onClick={onCustom}>
        <span className="drawer-group-label">
          <strong>{t('groupCustom')}</strong>
          <span className="hint">{t('drawerCustomHint')}</span>
        </span>
        <ChevronRight size={16} aria-hidden="true" />
      </button>
  </Drawer>;
}
