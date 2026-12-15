import { lazy, Suspense, useEffect, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { Shell, pages, type Page } from './components/Shell';
import { Loading } from './components/UI';
import { PageVisibilityContext } from './components/PageVisibility';
import { api } from './lib/api';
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
function currentPage(): Page {
  const hash = location.hash.slice(1);
  if (retiredHashes[hash]) return retiredHashes[hash];
  return pages.includes(hash as Page) ? hash as Page : 'overview';
}
export function App() {
  const [page, setPage] = useState(currentPage);
  const [visited, setVisited] = useState<Page[]>([currentPage()]);
  // A page may stand where the console's Usage page stood. Routed here so the
  // tab itself opens the plugin — not a duplicate entry beside it.
  const pluginPanels = useQuery({
    queryKey: ['plugin-panels'],
    queryFn: () => api.pluginPanels(),
    staleTime: 60_000,
  });
  const usagePage = (pluginPanels.data?.pages ?? []).find(entry => entry.replaces === 'usage');
  useEffect(() => {
    function navigate() {
      if (location.hash === '#main-content') return;
      const next = currentPage();
      setPage(next); setVisited(previous => previous.includes(next) ? previous : [...previous, next]);
      document.getElementById('main-content')?.focus({ preventScroll: true });
      window.scrollTo({ top: 0, behavior: 'instant' });
    }
    window.addEventListener('hashchange', navigate);
    return () => window.removeEventListener('hashchange', navigate);
  }, []);
  // Keep visited pages mounted: navigation and preference changes never reset form/request state.
  return <Shell page={page}>{visited.map(item => { const PageComponent = routeComponents[item]; const replacedPage = item === 'activity' ? usagePage : undefined;
    return <PageVisibilityContext.Provider key={item} value={page === item}><div hidden={page !== item}><Suspense fallback={<Loading />}>
      {replacedPage
        ? <PluginPageInline packageId={replacedPage.package_id} title={replacedPage.title || replacedPage.name} />
        : <PageComponent />}
    </Suspense></div></PageVisibilityContext.Provider>; })}<PluginSheetHost /></Shell>;
}
