import { lazy, Suspense, useEffect, useState } from 'react';
import { Shell, pages, type Page } from './components/Shell';
import { Loading } from './components/UI';
import { PageVisibilityContext } from './components/PageVisibility';
const routeComponents = {
  overview: lazy(() => import('./pages/Overview').then(module => ({ default: module.OverviewPage }))),
  sources: lazy(() => import('./pages/Sources').then(module => ({ default: module.SourcesPage }))),
  plugins: lazy(() => import('./pages/Plugins').then(module => ({ default: module.PluginsPage }))),
  subscriptions: lazy(() => import('./pages/Subscriptions').then(module => ({ default: module.SubscriptionsPage }))),
  keys: lazy(() => import('./pages/Keys').then(module => ({ default: module.KeysPage }))),
  activity: lazy(() => import('./pages/Activity').then(module => ({ default: module.ActivityPage }))),
};
function currentPage(): Page {
  const hash = location.hash.slice(1);
  return pages.includes(hash as Page) ? hash as Page : 'overview';
}
export function App() {
  const [page, setPage] = useState(currentPage);
  const [visited, setVisited] = useState<Page[]>([currentPage()]);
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
  return <Shell page={page}>{visited.map(item => { const PageComponent = routeComponents[item]; return <PageVisibilityContext.Provider key={item} value={page === item}><div hidden={page !== item}><Suspense fallback={<Loading />}><PageComponent /></Suspense></div></PageVisibilityContext.Provider>; })}</Shell>;
}
