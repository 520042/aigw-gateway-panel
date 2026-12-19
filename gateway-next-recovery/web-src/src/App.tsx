import { lazy, Suspense, useEffect, useMemo, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { Shell, pages, type Page } from './components/Shell';
import { Loading } from './components/UI';
import { PageVisibilityContext } from './components/PageVisibility';
import { api } from './lib/api';
import { pluginPageIdFromHash, pluginPageTitle, sidebarPluginPages } from './lib/pluginPages';
import { PluginSheetHost } from './pages/plugins/PluginSheet';
import { PluginPageInline } from './pages/plugins/PluginPage';
const routeComponents = {
  overview: lazy(() => import('./pages/Overview').then(module => ({ default: module.OverviewPage }))),
  providers: lazy(() => import('./pages/Providers').then(module => ({ default: module.ProvidersPage }))),
  plugins: lazy(() => import('./pages/Plugins').then(module => ({ default: module.PluginsPage }))),
  modelGroups: lazy(() => import('./pages/Models').then(module => ({ default: module.ModelsPage }))),
  keys: lazy(() => import('./pages/Keys').then(module => ({ default: module.KeysPage }))),
  activity: lazy(() => import('./pages/Activity').then(module => ({ default: module.ActivityPage }))),
};
/** Old bookmarks land on the new surface, never on a retired page. */
const retiredHashes: Record<string, Page> = { sources: 'providers', subscriptions: 'providers' };
export function pageFromHash(hash: string): Page {
  const raw = hash.replace(/^#/, '');
  if (retiredHashes[raw]) return retiredHashes[raw];
  return pages.includes(raw as Page) ? raw as Page : 'overview';
}
export function App() {
  const [hash, setHash] = useState(() => location.hash);
  const [visited, setVisited] = useState<Page[]>(() => [pageFromHash(location.hash)]);
  // Enabled page plugins (with or without `replaces`): the sidebar group and the
  // `#plugin-page/<package_id>` view both come from this one answer. A page may
  // also stand where the console's Usage page stood — routed here so the tab
  // itself opens the plugin, not a duplicate entry beside it.
  const pluginPanels = useQuery({
    queryKey: ['plugin-panels'],
    queryFn: () => api.pluginPanels(),
    staleTime: 60_000,
  });
  const usagePage = (pluginPanels.data?.pages ?? []).find(entry => entry.replaces === 'usage');
  const sidebarPages = useMemo(() => sidebarPluginPages(pluginPanels.data?.entries), [pluginPanels.data]);
  const pluginId = pluginPageIdFromHash(hash);
  // An id that is unknown or no longer enabled falls back to Overview (below).
  const activePlugin = pluginId ? sidebarPages.find(entry => entry.package_id === pluginId) ?? null : null;
  const currentPage = pageFromHash(hash);
  useEffect(() => {
    function navigate() {
      if (location.hash === '#main-content') return;
      setHash(location.hash);
      document.getElementById('main-content')?.focus({ preventScroll: true });
      window.scrollTo({ top: 0, behavior: 'instant' });
    }
    window.addEventListener('hashchange', navigate);
    return () => window.removeEventListener('hashchange', navigate);
  }, []);
  // Keep visited pages mounted: navigation and preference changes never reset form/request state.
  useEffect(() => {
    if (activePlugin) return;
    setVisited(previous => previous.includes(currentPage) ? previous : [...previous, currentPage]);
  }, [currentPage, activePlugin]);
  const activePluginView = activePlugin
    ? { package_id: activePlugin.package_id, title: pluginPageTitle(activePlugin) }
    : null;
  return <Shell page={currentPage} pluginPages={sidebarPages} activePlugin={activePluginView}>
    {visited.map(item => {
      const PageComponent = routeComponents[item];
      const replacedPage = item === 'activity' ? usagePage : undefined;
      const visible = !activePlugin && currentPage === item;
      return <PageVisibilityContext.Provider key={item} value={visible}><div hidden={!visible}><Suspense fallback={<Loading />}>
        {replacedPage
          ? <PluginPageInline packageId={replacedPage.package_id} title={replacedPage.title || replacedPage.name} />
          : <PageComponent />}
      </Suspense></div></PageVisibilityContext.Provider>;
    })}
    {activePlugin && <PageVisibilityContext.Provider value={true}><div><Suspense fallback={<Loading />}>
      <PluginPageInline key={activePlugin.package_id} packageId={activePlugin.package_id} title={pluginPageTitle(activePlugin)} />
    </Suspense></div></PageVisibilityContext.Provider>}
    <PluginSheetHost />
  </Shell>;
}
