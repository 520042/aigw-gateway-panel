import { Activity, ArrowRightLeft, Boxes, Cable, ChevronRight, KeyRound, LayoutDashboard, LogOut, Package } from 'lucide-react';
import type { ReactNode } from 'react';
import { useHealth } from '../lib/queries';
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
export interface ShellProps { page: Page; children: ReactNode }
export function Shell({ page, children }: ShellProps) {
  const { t } = usePreferences();
  const { logout } = useAuth();
  const health = useHealth();
  return <div className="app-shell"><a className="skip-link" href="#main-content">{t('skip')}</a>
    <aside className="sidebar"><a className="brand" href="#overview"><span className="brand-icon"><ArrowRightLeft size={21} /></span><div><strong>gateway<span className="brand-dot">·</span>next</strong><small>{t('console')}</small></div></a>
      <span className="nav-label">{t('workspace')}</span><nav aria-label={t('navigation')}>{pages.map(item => { const Icon = icons[item]; return <a key={item} href={`#${item}`} className={`nav-item${page === item ? ' active' : ''}`} aria-current={page === item ? 'page' : undefined} data-testid={`nav-${item}`}><Icon size={18} /><span>{t(item)}</span>{page === item && <span className="nav-dot" />}</a>; })}</nav>
      <div className="sidebar-bottom"><div className="sidebar-status"><span className={`status-dot ${health.isSuccess && !health.error ? 'good' : ''}`} /><span>{t(health.isPending ? 'loading' : health.isError ? 'offline' : 'online')}</span>{health.data && <small className="mono">v{health.data.version}</small>}</div><p>{t('footer')}</p></div>
    </aside><div className="main-shell"><header className="topbar"><div className="breadcrumb"><span>{t('workspace')}</span><ChevronRight size={14} /><strong>{t(page)}</strong></div>
      <div className="header-actions"><PreferenceControls />
        <button className="button admin-button" data-testid="admin-auth" onClick={logout} title={t('logout')} aria-label={t('logout')}><LogOut size={15} /><span>{t('logout')}</span></button>
      </div></header><main id="main-content" tabIndex={-1}>{children}</main></div>
  </div>;
}
