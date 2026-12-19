import { Activity, ArrowRightLeft, Boxes, Cable, ChevronRight, KeyRound, LayoutDashboard, LogOut, Package, Puzzle } from 'lucide-react';
import type { ReactNode } from 'react';
import { useHealth } from '../lib/queries';
import { pluginPageHref, pluginPageTitle } from '../lib/pluginPages';
import type { PluginPageEntry } from '../lib/types';
import { usePreferences } from './Preferences';
import { useAuth } from './Auth';
import { PreferenceControls } from './PreferenceControls';
// `plugins` is gone: adapters are facts about a source, so they are shown inside
// the source's own row on the models page rather than as a catalogue of their own.
// `subscriptions` became `models`: the page's job is models and the groups they
// belong to, and account renewal is a section within it.
export const pages = ['overview', 'providers', 'plugins', 'modelGroups', 'keys', 'activity'] as const;
export type Page = typeof pages[number];
const icons = { overview: LayoutDashboard, providers: Cable, plugins: Package, modelGroups: Boxes, keys: KeyRound, activity: Activity };
export interface ShellProps {
  page: Page;
  children: ReactNode;
  /** Enabled page plugins (minus ones that already replaced a built-in tab). */
  pluginPages?: PluginPageEntry[];
  /** Set while a plugin page (`#plugin-page/<id>`) is the view on screen. */
  activePlugin?: { package_id: string; title: string } | null;
}
export function Shell({ page, children, pluginPages = [], activePlugin = null }: ShellProps) {
  const { t } = usePreferences();
  const { logout } = useAuth();
  const health = useHealth();
  return <div className="app-shell"><a className="skip-link" href="#main-content">{t('skip')}</a>
    <aside className="sidebar"><a className="brand" href="#overview"><span className="brand-icon"><ArrowRightLeft size={21} /></span><div><strong>gateway<span className="brand-dot">·</span>next</strong><small>{t('console')}</small></div></a>
      <span className="nav-label">{t('workspace')}</span><nav aria-label={t('navigation')}>{pages.map(item => { const Icon = icons[item]; const active = !activePlugin && page === item; return <a key={item} href={`#${item}`} className={`nav-item${active ? ' active' : ''}`} aria-current={active ? 'page' : undefined} data-testid={`nav-${item}`}><Icon size={18} /><span>{t(item)}</span>{active && <span className="nav-dot" />}</a>; })}</nav>
      {pluginPages.length > 0 && <>
        <span className="nav-label sidebar-pages-label">{t('pluginPages')}</span>
        <nav className="sidebar-pages" aria-label={t('pluginPages')}>{pluginPages.map(entry => {
          const title = pluginPageTitle(entry);
          const active = activePlugin?.package_id === entry.package_id;
          return <a key={entry.package_id} href={pluginPageHref(entry.package_id)} className={`nav-item${active ? ' active' : ''}`} aria-current={active ? 'page' : undefined} data-testid={`nav-plugin-page-${entry.package_id}`} title={title}><Puzzle size={18} /><span>{title}</span>{active && <span className="nav-dot" />}</a>;
        })}</nav>
      </>}
      <div className="sidebar-bottom"><div className="sidebar-status"><span className={`status-dot ${health.isSuccess && !health.error ? 'good' : ''}`} /><span>{t(health.isPending ? 'loading' : health.isError ? 'offline' : 'online')}</span>{health.data && <small className="mono">v{health.data.version}</small>}</div><p>{t('footer')}</p></div>
    </aside><div className="main-shell"><header className="topbar"><div className="breadcrumb"><span>{t('workspace')}</span><ChevronRight size={14} />{activePlugin ? <><span>{t('pluginPages')}</span><ChevronRight size={14} /><strong>{activePlugin.title}</strong></> : <strong>{t(page)}</strong>}</div>
      <div className="header-actions"><PreferenceControls />
        <button className="button admin-button" data-testid="admin-auth" onClick={logout} title={t('logout')} aria-label={t('logout')}><LogOut size={15} /><span>{t('logout')}</span></button>
      </div></header><main id="main-content" tabIndex={-1}>{children}</main></div>
  </div>;
}
