/**
 * `magpie.openPlugin(name)` from inside a page, and the sheet that answers it.
 *
 * A page cannot navigate the console: it posts a bridge call naming an npm
 * package, and the console opens the same install sheet Discover shows. The
 * request is kept outside React so a panel on any page can raise it and the one
 * sheet host in `App` renders it.
 */

/** An npm package name, as the install endpoints accept one. */
export const NPM_NAME = /^(?:@[a-z0-9][a-z0-9._~-]*\/)?[a-z0-9][a-z0-9._~-]*$/;

type Listener = (name: string | null) => void;

let requested: string | null = null;
const listeners = new Set<Listener>();

/** Open the sheet for a package name; `null` closes whatever is open. */
export function requestPluginSheet(name: string | null) {
  requested = name;
  for (const listener of listeners) listener(name);
}

export function subscribePluginSheet(listener: Listener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function currentPluginSheet(): string | null {
  return requested;
}
