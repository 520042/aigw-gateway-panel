import { useEffect, useRef, useState } from 'react';
import { api } from '../../lib/api';
import { usePreferences } from '../../components/Preferences';
import { Drawer } from '../../components/Drawer';
import { ErrorNotice, Loading, PageHeading } from '../../components/UI';
import { sanitize } from '../../lib/format';
import { usePluginBridge } from './usePluginBridge';

export interface PluginPageAction {
  id: string;
  provider?: { id: string; name: string };
  agent?: { id: string; name: string };
}

/**
 * A community page plugin, in its own sandboxed frame.
 *
 * The frame loads the package's files from `/pkg-page/<id>/<token>/…`, which the
 * gateway serves with `connect-src 'none'` and no inline script: the page has no
 * network of its own. Everything it reads comes back through this component,
 * which answers the bridge's messages and forwards each `read` to the gateway,
 * where the package's declared `permissions` decide what is allowed.
 *
 * The token is per-open and short-lived; it is not the admin token, so a page
 * cannot use it to reach anything but its own files and its own reads.
 */
export function PluginPage({ packageId, title, action, onClose }: {
  packageId: string;
  title: string;
  /** A menu item picked on a provider or agent row, delivered once the page asks. */
  action?: PluginPageAction | null;
  onClose: () => void;
}) {
  return <Drawer title={sanitize(title)} onClose={onClose} testId="plugin-page" wide>
    <PluginFrame packageId={packageId} title={title} action={action} />
  </Drawer>;
}

/**
 * The frame in the page area, for a page that takes the place of a built-in
 * one (`magpie.page.replaces`). Same sandbox and bridge as the drawer's.
 */
export function PluginPageInline({ packageId, title, action }: {
  packageId: string;
  title: string;
  action?: PluginPageAction | null;
}) {
  const { t } = usePreferences();
  return <div className="page stack" data-testid="plugin-page-inline">
    <PageHeading title={sanitize(title)} description={t('pluginPageInlineHint')} />
    <PluginFrame packageId={packageId} title={title} action={action} />
  </div>;
}

/**
 * The frame inside a console section, for a page that takes the place of the
 * console's routing surface (`magpie.page.replaces = "routing"`). The console
 * keeps its model catalogue; only the group/alias controls are handed over.
 */
export function PluginPageEmbedded({ packageId, title }: {
  packageId: string;
  title: string;
}) {
  const { t } = usePreferences();
  return <section className="panel" data-testid="plugin-page-routing">
    <div className="section-heading">
      <div><h2>{sanitize(title)}</h2><p className="hint">{t('pluginPageRoutingHint')}</p></div>
    </div>
    <PluginFrame packageId={packageId} title={title} />
  </section>;
}

/**
 * How long an opened page may stay silent. The reference isolates a broken page
 * the same way: no `ready` inside its window and the view becomes a card, while
 * every other page keeps working. A page is given longer than a panel because a
 * full page boots its own service and paints more.
 */
const PAGE_READY_TIMEOUT_MS = 15_000;

function PluginFrame({ packageId, title, action }: {
  packageId: string;
  title: string;
  action?: PluginPageAction | null;
}) {
  const { t, theme } = usePreferences();
  const [session, setSession] = useState<{
    base: string; frameUrl: string; permissions: string[]; serviceError: string | null;
  } | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [ready, setReady] = useState(false);
  // The page never said hello: its frame is replaced by a card that says so,
  // instead of a blank or a browser error page nobody can explain.
  const [stalled, setStalled] = useState(false);
  const readyRef = useRef(false);
  // Any bridge traffic counts, because a page is not required to await `ready`:
  // one that reads on load is obviously working, and killing it would be worse
  // than the silence the card is meant to explain.
  const spokenRef = useRef(false);
  // Opening failed, and the effect only runs when this changes: clearing the
  // error alone left the frame on a spinner that never retried.
  const [attempt, setAttempt] = useState(0);
  // `page/open` answers only after a declared page service has started or given
  // up, which can be half a minute. Without a word the operator watches a
  // spinner and assumes the console is broken.
  const [slow, setSlow] = useState(false);
  const frame = useRef<HTMLIFrameElement | null>(null);
  const sentAction = useRef<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    readyRef.current = false;
    spokenRef.current = false;
    setReady(false);
    setStalled(false);
    setError(null);
    setSession(null);
    setSlow(false);
    const slowTimer = window.setTimeout(() => { if (!cancelled) setSlow(true); }, 10_000);
    api.openPluginPage(packageId)
      .then(page => {
        if (cancelled) return;
        setSession({
          base: page.base,
          frameUrl: page.frame_url,
          permissions: page.page.permissions ?? [],
          serviceError: page.service_error,
        });
      })
      .catch(reason => { if (!cancelled) setError(reason); })
      .finally(() => { window.clearTimeout(slowTimer); });
    return () => { cancelled = true; window.clearTimeout(slowTimer); };
  }, [packageId, attempt]);

  // Measured from the frame starting to load (the session), not from the click:
  // `page/open` itself can spend half a minute starting the page's service, and
  // that wait is already explained by `pluginPageStarting`.
  useEffect(() => {
    if (!session) return;
    const timer = window.setTimeout(() => {
      if (!spokenRef.current) setStalled(true);
    }, PAGE_READY_TIMEOUT_MS);
    return () => window.clearTimeout(timer);
  }, [session]);

  usePluginBridge({
    session,
    frame,
    theme,
    onReady: () => {
      readyRef.current = true;
      spokenRef.current = true;
      setReady(true);
      setStalled(false);
    },
    onActivity: () => {
      spokenRef.current = true;
      setStalled(false);
    },
  });

  // A menu item picked before the page was ready waits for its `ready`; the
  // page's own `onAction` queues it further if it registered its handler later.
  useEffect(() => {
    if (!ready || !action) return;
    const key = `${action.id}:${action.provider?.id ?? ''}:${action.agent?.id ?? ''}`;
    if (sentAction.current === key) return;
    sentAction.current = key;
    frame.current?.contentWindow?.postMessage(
      { magpieAction: true, id: action.id, provider: action.provider, agent: action.agent },
      '*',
    );
  }, [ready, action]);

  return <div className="stack plugin-page-frame">
    {error ? <ErrorNotice error={error} retry={() => setAttempt(current => current + 1)} />
      : !session ? <>
          <Loading />
          {slow && <p className="hint" data-testid="plugin-page-starting">{t('pluginPageStarting')}</p>}
        </>
        : stalled ? <div className="plugin-page-stalled" data-testid="plugin-page-stalled">
            <strong>{t('pluginPageStopped', { name: title })}</strong>
            <p className="hint">{t('pluginPageStoppedHint')}</p>
            {session.serviceError && <p className="hint hint-warn">
              {t('pluginPageServiceFailed', { reason: session.serviceError })}
            </p>}
            <button type="button" className="button button-small" data-testid="plugin-page-retry"
              onClick={() => setAttempt(current => current + 1)}>
              {t('retry')}
            </button>
          </div>
        : <iframe
            ref={frame}
            title={title}
            className="plugin-page-iframe"
            // No `allow-same-origin`: the frame is an opaque origin even though
            // its files come from this host, so it cannot reach the console's
            // storage or cookies. Scripts and forms are all it may do.
            sandbox="allow-scripts"
            referrerPolicy="no-referrer"
            src={session.frameUrl}
          />}
    {/* A page whose own service would not start still opens; saying so is
        better than a blank frame the operator cannot explain. */}
    {session?.serviceError && !stalled && <p className="hint hint-warn" data-testid="plugin-page-service">
      {t('pluginPageServiceFailed', { reason: session.serviceError })}
    </p>}
    {session && <p className="hint" data-testid="plugin-page-permissions">
      {t('pluginPagePermissions', {
        permissions: session.permissions.length ? session.permissions.join(', ') : t('pluginPageNoPermissions'),
      })}
    </p>}
  </div>;
}
