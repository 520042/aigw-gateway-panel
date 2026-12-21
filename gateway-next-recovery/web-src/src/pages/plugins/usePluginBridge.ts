import { useEffect, useRef } from 'react';
import { api } from '../../lib/api';
import { NPM_NAME, requestPluginSheet } from '../../lib/pluginSheet';

/**
 * The console side of a page's bridge.
 *
 * One hook serves both a full page (a drawer) and a panel (a card in a console
 * page): the frame is the same sandbox, the calls are the same, and the
 * difference is only where it sits and how tall it may grow. Everything a page
 * asks for is answered here; the gateway re-checks permissions on its side.
 */

export interface BridgeSession {
  base: string;
  permissions: string[];
}

interface BridgeMessage {
  magpieBridge?: boolean;
  magpiePanelHeight?: boolean;
  id?: number;
  kind?: string;
  height?: unknown;
  payload?: { name?: string; params?: unknown; value?: unknown };
}

/**
 * The reference lets `openPlugin` be called once each 1.5 seconds; the bridge
 * refuses repeats, and so does the console — a page cannot bypass its own copy
 * of the bridge by posting the message itself.
 */
let lastSheetAt = 0;

export function usePluginBridge(options: {
  session: BridgeSession | null;
  frame: React.RefObject<HTMLIFrameElement | null>;
  theme: 'light' | 'dark';
  onReady?: () => void;
  onHeight?: (height: number) => void;
  /** Any message at all from the frame, not only `ready`: proof of life. */
  onActivity?: () => void;
}) {
  const { session, frame, theme } = options;
  // Callbacks change every render; keeping them in a ref means the message
  // listener is registered once per session instead of once per render.
  const handlers = useRef({ onReady: options.onReady, onHeight: options.onHeight, onActivity: options.onActivity });
  handlers.current = { onReady: options.onReady, onHeight: options.onHeight, onActivity: options.onActivity };
  const themeRef = useRef(theme);
  themeRef.current = theme;

  useEffect(() => {
    frame.current?.contentWindow?.postMessage({ magpieTheme: true, theme }, '*');
  }, [theme, frame]);

  useEffect(() => {
    if (!session) return;
    const onMessage = (event: MessageEvent) => {
      const message = event.data as BridgeMessage | null;
      if (!message || typeof message !== 'object') return;
      const window_ = frame.current?.contentWindow;
      if (window_ && event.source !== window_) return;
      // A page that reads, saves an option or asks for a sheet is alive even if
      // it never awaited `magpie.ready`; only total silence counts as stalled.
      if (message.magpieBridge === true || message.magpiePanelHeight === true) {
        handlers.current.onActivity?.();
      }
      if (message.magpiePanelHeight === true) {
        if (typeof message.height === 'number') handlers.current.onHeight?.(message.height);
        return;
      }
      if (message.magpieBridge !== true || typeof message.id !== 'number') return;
      const reply = (ok: boolean, data?: unknown, errorText?: string) => {
        window_?.postMessage(
          { magpieBridgeReply: true, id: message.id, ok, data, error: errorText },
          '*',
        );
      };
      const kind = message.kind ?? '';
      if (kind === 'ready') {
        reply(true, { theme: themeRef.current });
        handlers.current.onReady?.();
        return;
      }
      if (kind === 'read') {
        const name = String(message.payload?.name ?? '');
        // The gateway enforces the same list; this check only makes the refusal
        // immediate and names what was asked for.
        if (!session.permissions.includes(name)) {
          reply(false, undefined, `this page declares no "${name}" permission`);
          return;
        }
        api.readPluginPage(session.base, name, message.payload?.params ?? null)
          .then(data => reply(true, data))
          .catch(reason => reply(false, undefined, reason instanceof Error ? reason.message : String(reason)));
        return;
      }
      if (kind === 'options.get') {
        api.readPluginPageOptions(session.base)
          .then(data => reply(true, data))
          .catch(reason => reply(false, undefined, reason instanceof Error ? reason.message : String(reason)));
        return;
      }
      if (kind === 'options.set') {
        api.savePluginPageOptions(session.base, message.payload?.value ?? {})
          .then(data => reply(true, data))
          .catch(reason => reply(false, undefined, reason instanceof Error ? reason.message : String(reason)));
        return;
      }
      if (kind === 'openPlugin') {
        const name = String(message.payload?.name ?? '').trim();
        if (!NPM_NAME.test(name)) {
          reply(false, undefined, 'openPlugin takes an npm package name');
          return;
        }
        // The reference opens the sheet only while the page is in view and no
        // other dialog is open; stacking sheets is what the guard prevents.
        if (document.querySelector('dialog[open]')) {
          reply(false, undefined, 'another dialog is open');
          return;
        }
        const now = Date.now();
        if (now - lastSheetAt < 1500) {
          reply(false, undefined, 'openPlugin can be called once each 1.5 seconds');
          return;
        }
        lastSheetAt = now;
        requestPluginSheet(name);
        reply(true, { opened: name });
        return;
      }
      reply(false, undefined, `unknown bridge call "${kind}"`);
    };
    window.addEventListener('message', onMessage);
    return () => window.removeEventListener('message', onMessage);
  }, [session, frame]);
}
