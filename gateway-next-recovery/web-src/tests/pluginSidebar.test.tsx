// @vitest-environment jsdom
//
// Page plugins in the sidebar: an enabled page package (with or without a
// `replaces`) gets a clickable entry of its own under a "Plugin pages" group,
// and `#plugin-page/<package_id>` names the view. A page that already replaced
// a built-in tab is not listed twice.
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { Shell } from '../src/components/Shell';
import { pageFromHash } from '../src/App';
import { pluginPageHref, pluginPageIdFromHash, pluginPageTitle, sidebarPluginPages } from '../src/lib/pluginPages';
import type { PluginPageEntry } from '../src/lib/types';

vi.mock('../src/lib/queries', () => ({
  useHealth: () => ({ isSuccess: true, isPending: false, isError: false, data: { version: '0.2.0' } }),
}));
vi.mock('../src/components/Auth', () => ({ useAuth: () => ({ logout: () => {} }) }));

const plain: PluginPageEntry = {
  package_id: 'pkg_fp', package: '@magpie-community/page-fingerprint', name: 'Fingerprint',
  title: 'Fingerprint board', icon: 'page/icon.svg', replaces: null, permissions: ['usage:summary'],
};
const replacedUsage: PluginPageEntry = {
  package_id: 'pkg_usage', package: '@magpie-community/page-usage', name: 'Usage glance',
  title: 'Usage glance', icon: null, replaces: 'usage', permissions: ['usage:summary'],
};
const replacedRouting: PluginPageEntry = {
  package_id: 'pkg_routing', package: '@magpie-community/routing-demo', name: 'Routing demo',
  title: 'Routing board', icon: null, replaces: 'routing', permissions: ['providers:list'],
};
const inertReplaces: PluginPageEntry = {
  package_id: 'pkg_lib', package: '@magpie-community/library-demo', name: 'Library demo',
  title: '', icon: null, replaces: 'library', permissions: [],
};

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function () { this.setAttribute('open', ''); };
  HTMLDialogElement.prototype.close = function () { this.removeAttribute('open'); };
});
beforeEach(() => {
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: { getItem: () => null, setItem: () => {}, removeItem: () => {}, clear: () => {} },
  });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

function mount(ui: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><PreferencesProvider>{ui}</PreferencesProvider></QueryClientProvider>);
}

describe('sidebar plugin pages', () => {
  it('lists enabled page packages that did not take over a built-in tab', () => {
    const listed = sidebarPluginPages([plain, replacedUsage, replacedRouting, inertReplaces]);
    expect(listed.map(entry => entry.package_id)).toEqual(['pkg_fp', 'pkg_lib']);
  });

  it('titles fall back from title to name to package', () => {
    expect(pluginPageTitle(plain)).toBe('Fingerprint board');
    expect(pluginPageTitle({ ...plain, title: null })).toBe('Fingerprint');
    expect(pluginPageTitle({ ...plain, title: '  ', name: '' })).toBe('@magpie-community/page-fingerprint');
  });

  it('parses #plugin-page/<package_id> and ignores every other hash', () => {
    expect(pluginPageIdFromHash('#plugin-page/pkg_fp')).toBe('pkg_fp');
    expect(pluginPageIdFromHash('#plugin-page/pkg%20one')).toBe('pkg one');
    expect(pluginPageIdFromHash('#plugin-page/')).toBeNull();
    expect(pluginPageIdFromHash('#overview')).toBeNull();
    expect(pluginPageIdFromHash('')).toBeNull();
    expect(pluginPageHref('pkg_fp')).toBe('#plugin-page/pkg_fp');
  });

  it('keeps the six built-in pages as before; unknown hashes land on Overview', () => {
    expect(pageFromHash('#providers')).toBe('providers');
    expect(pageFromHash('#sources')).toBe('providers');
    expect(pageFromHash('#plugin-page/pkg_fp')).toBe('overview');
    expect(pageFromHash('#nope')).toBe('overview');
  });

  it('renders a clickable sidebar entry for each page plugin', () => {
    mount(<Shell page="overview" pluginPages={[plain, inertReplaces]}>body</Shell>);
    const link = screen.getByTestId('nav-plugin-page-pkg_fp');
    expect(link.getAttribute('href')).toBe('#plugin-page/pkg_fp');
    expect(link.textContent).toContain('Fingerprint board');
    expect(screen.getByTestId('nav-plugin-page-pkg_lib').textContent).toContain('Library demo');
    // The built-in navigation is untouched.
    expect(screen.getByTestId('nav-overview').getAttribute('aria-current')).toBe('page');
  });

  it('highlights the active plugin page instead of a built-in page and shows it in the breadcrumb', () => {
    const { container } = mount(
      <Shell page="overview" pluginPages={[plain]} activePlugin={{ package_id: 'pkg_fp', title: 'Fingerprint board' }}>body</Shell>,
    );
    const active = screen.getByTestId('nav-plugin-page-pkg_fp');
    expect(active.getAttribute('aria-current')).toBe('page');
    expect(active.className).toContain('active');
    expect(screen.getByTestId('nav-overview').getAttribute('aria-current')).toBeNull();
    expect(container.querySelector('.breadcrumb')?.textContent).toContain('Fingerprint board');
  });

  it('renders no plugin-pages group when there are no page plugins', () => {
    mount(<Shell page="overview" pluginPages={[]}>body</Shell>);
    expect(screen.queryByTestId(/^nav-plugin-page-/)).toBeNull();
    expect(document.querySelector('.sidebar-pages')).toBeNull();
  });
});
