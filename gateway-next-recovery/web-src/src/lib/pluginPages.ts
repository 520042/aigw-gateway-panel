// Page plugins in the console's sidebar: which of the enabled page packages get
// an entry of their own, and how a hash names one of them.
//
// The reference (magpie) puts a plugin's page under Plugins in the sidebar. A
// page that takes a built-in's place (`replaces: "usage"` / `"routing"`) already
// has its entry there (the tab itself opens the plugin), so it is left out of
// the sidebar group to avoid two entries for one page.
import type { PluginPageEntry } from './types';

const TAKEOVER = new Set(['usage', 'routing']);

/** Enabled page packages that get a sidebar entry, in the order the API lists them. */
export function sidebarPluginPages(entries: PluginPageEntry[] | null | undefined): PluginPageEntry[] {
  // Runtime guard: a payload without `entries` (an older backend or a test stub
  // that answers `[]`) must read as "no page plugins", never crash the shell.
  if (!Array.isArray(entries)) return [];
  return entries.filter(entry => !entry.replaces || !TAKEOVER.has(entry.replaces));
}

/** The label a sidebar entry / breadcrumb shows: declared title, else the name. */
export function pluginPageTitle(entry: PluginPageEntry): string {
  return (entry.title ?? '').trim() || entry.name || entry.package;
}

/** `#plugin-page/<package_id>` → the package id, or null for any other hash. */
export function pluginPageIdFromHash(hash: string): string | null {
  const raw = hash.replace(/^#/, '');
  const prefix = 'plugin-page/';
  if (!raw.startsWith(prefix)) return null;
  const id = raw.slice(prefix.length).trim();
  if (!id) return null;
  try {
    return decodeURIComponent(id);
  } catch {
    return null;
  }
}

/** The href a sidebar entry points at. */
export function pluginPageHref(packageId: string): string {
  return `#plugin-page/${encodeURIComponent(packageId)}`;
}
