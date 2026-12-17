import { useEffect, useRef, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api } from '../../lib/api';
import type { PluginPanelInfo } from '../../lib/types';
import { usePreferences } from '../../components/Preferences';
import { Loading } from '../../components/UI';
import { sanitize } from '../../lib/format';
import { usePluginBridge } from './usePluginBridge';

/**
 * Panels an enabled package puts into a console page (`magpie.panels`).
 *
 * Each is a page of its own in the package — same sandbox, same bridge, same
 * declared reads — drawn in a card under its title and as tall as it draws (up
 * to 2400px, the reference's cap). A panel that throws or does not answer in ten
 * seconds says so in its own place and the console around it keeps working.
 */

const PANEL_TIMEOUT_MS = 10_000;
const PANEL_MAX_HEIGHT = 2400;
const PANEL_MIN_HEIGHT = 60;

export function PluginPanels({ slot, className }: {
  slot: PluginPanelInfo['slot'];
  className?: string;
}) {
  const query = useQuery({
    queryKey: ['plugin-panels'],
    queryFn: () => api.pluginPanels(),
    staleTime: 30_000,
  });
  const panels = (query.data?.panels ?? []).filter(panel => panel.slot === slot);
  if (!panels.length) return null;
  return <div className={`plugin-panels ${className ?? ''}`.trim()}>
    {panels.map(panel => <PluginPanel key={`${panel.package_id}:${panel.file}`} panel={panel} />)}
  </div>;
}

function PluginPanel({ panel }: { panel: PluginPanelInfo }) {
  const { t, theme } = usePreferences();
  const [attempt, setAttempt] = useState(0);
  const [session, setSession] = useState<{ base: string; frameUrl: string; permissions: string[] } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [height, setHeight] = useState(180);
  const frame = useRef<HTMLIFrameElement | null>(null);
  const readyRef = useRef(false);
  const title = panel.title || panel.name;
  // `t` is a new function each render; depending on it would reopen the panel on
  // every render. The message itself only changes when the language does.
  const timeoutText = t('pluginPanelTimeout');

  useEffect(() => {
    let cancelled = false;
    readyRef.current = false;
    setSession(null);
    setError(null);
    api.openPluginPage(panel.package_id, panel.file)
      .then(page => {
        if (cancelled) return;
        setSession({
          base: page.base,
          frameUrl: page.frame_url,
          permissions: page.page.permissions ?? [],
        });
      })
      .catch(reason => {
        if (!cancelled) setError(reason instanceof Error ? reason.message : String(reason));
      });
    // "Doesn't answer in 10 seconds" is measured from the open, and only until
    // the bridge's `ready`: a page that loaded and then went quiet is the page's
    // own business, as the reference treats it.
    const timer = window.setTimeout(() => {
      if (!cancelled && !readyRef.current) setError(timeoutText);
    }, PANEL_TIMEOUT_MS);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [panel.package_id, panel.file, attempt, timeoutText]);

  usePluginBridge({
    session,
    frame,
    theme,
    onReady: () => {
      readyRef.current = true;
      setError(null);
    },
    onHeight: value => {
      if (!Number.isFinite(value)) return;
      setHeight(Math.min(PANEL_MAX_HEIGHT, Math.max(PANEL_MIN_HEIGHT, Math.ceil(value))));
    },
  });

  return <section className="plugin-panel" data-testid={`plugin-panel-${panel.package_id}:${panel.file}`}>
    <h3 className="plugin-panel-title">{sanitize(title)}</h3>
    {error
      ? <div className="plugin-panel-failed">
          <p className="hint">{t('pluginPanelStopped', { name: title })}</p>
          <button type="button" className="button button-small" onClick={() => setAttempt(current => current + 1)}>
            {t('pluginPanelRetry')}
          </button>
        </div>
      : !session ? <Loading />
        : <iframe
            ref={frame}
            title={title}
            className="plugin-panel-iframe"
            style={{ height }}
            sandbox="allow-scripts"
            referrerPolicy="no-referrer"
            src={session.frameUrl}
          />}
  </section>;
}
