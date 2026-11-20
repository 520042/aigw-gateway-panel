import { useEffect, useRef, useState } from 'react';
import { ExternalLink, LoaderCircle } from 'lucide-react';
import { api } from '../../lib/api';
import { usePreferences } from '../../components/Preferences';
import { ErrorNotice } from '../../components/UI';
import { Drawer } from '../../components/Drawer';
import { sanitize } from '../../lib/format';
import type { LoginStart, Provider } from '../../lib/types';

export interface LoginDrawerProps {
  provider: Provider;
  /** Account name, prefilled from the platform. */
  name: string;
  onClose: () => void;
  onAuthorized: () => void;
}

type Phase = 'starting' | 'waiting' | 'authorized' | 'failed';

/** Poll cadence. The platform decides how long a login takes; this only bounds
 *  how often the console asks, and it is slow enough not to look like a spin. */
const POLL_INTERVAL_MS = 3000;

/**
 * Drive one platform login.
 *
 * The lifecycle is the part that goes wrong in practice, so it is explicit:
 *
 *   starting -> waiting -> authorized | failed
 *
 * Polling stops on unmount *and* on a generation change, because the console
 * keeps pages mounted when they are hidden — clearing a timer is not enough if an
 * in-flight request can still enqueue another one. A poll that reports `pending`
 * keeps the flow alive even when the check itself failed: the operator may still
 * be signing in, and a transport blip is not their fault.
 */
export function LoginDrawer({ provider, name, onClose, onAuthorized }: LoginDrawerProps) {
  const { t } = usePreferences();
  const [phase, setPhase] = useState<Phase>('starting');
  const [start, setStart] = useState<LoginStart | null>(null);
  const [error, setError] = useState<unknown>(null);
  /** Bumped whenever this drawer's flow must be abandoned. */
  const generation = useRef(0);
  // The parent passes an inline callback, which is a new function every render.
  // Holding it in a ref keeps the poll effect stable: a changing dependency tore
  // the effect down and rebuilt it, cancelling the in-flight poll before it could
  // report success — a login that worked would never have been noticed.
  const authorized = useRef(onAuthorized);
  authorized.current = onAuthorized;
  const timer = useRef<number | null>(null);

  useEffect(() => {
    const mine = ++generation.current;
    let cancelled = false;
    const stop = () => {
      if (timer.current !== null) {
        window.clearTimeout(timer.current);
        timer.current = null;
      }
    };
    void (async () => {
      try {
        const started = await api.startPlatformLogin({ platform: provider.id, name });
        if (cancelled || generation.current !== mine) return;
        setStart(started);
        setPhase('waiting');
      } catch (failure) {
        if (cancelled || generation.current !== mine) return;
        setError(failure);
        setPhase('failed');
      }
    })();
    return () => {
      cancelled = true;
      // Invalidate in-flight callbacks as well as the timer: an awaiting fetch
      // still resolves after cleanup.
      generation.current += 1;
      stop();
    };
  }, [provider.id, name]);

  // Poll only while a flow is outstanding. The loop is driven by a timer rather
  // than setInterval so a slow answer cannot stack requests.
  useEffect(() => {
    if (phase !== 'waiting' || !start) return;
    const mine = generation.current;
    let stopped = false;
    const tick = async () => {
      if (stopped || generation.current !== mine) return;
      try {
        const state = await api.pollPlatformLogin(start.login_id);
        if (stopped || generation.current !== mine) return;
        if (state.status === 'authorized') {
          setPhase('authorized');
          authorized.current();
          return;
        }
      } catch (failure) {
        if (stopped || generation.current !== mine) return;
        // A rejected poll is reported but does not kill the flow: 410 is the one
        // answer that means the flow is gone, so only that stops the loop.
        setError(failure);
        if (failure instanceof Error && /LOGIN_EXPIRED/.test(failure.message)) {
          setPhase('failed');
          return;
        }
      }
      timer.current = window.setTimeout(() => { void tick(); }, POLL_INTERVAL_MS);
    };
    void tick();
    return () => {
      stopped = true;
      if (timer.current !== null) {
        window.clearTimeout(timer.current);
        timer.current = null;
      }
    };
  }, [phase, start]);

  async function cancel() {
    generation.current += 1;
    if (timer.current !== null) window.clearTimeout(timer.current);
    // A failed cancel must not clear the id: the operator would lose the ability
    // to retry cancelling or to keep waiting on a flow that is still live.
    if (start) {
      try { await api.cancelPlatformLogin(start.login_id); } catch { /* keep the id */ }
    }
    onClose();
  }

  const userCode = start?.detail?.user_code;
  const qr = start?.detail?.qr_png;
  // A QR payload is either raw base64 or already a data URI; accept both rather
  // than requiring the platform to normalise it.
  const qrSrc = qr ? (qr.startsWith('data:') ? qr : `data:image/png;base64,${qr}`) : null;
  // A drawer, like the picker and the form. It used to be an inline `panel`
  // rendered at the bottom of the sources page: on a phone, tapping "log in"
  // appeared to do nothing at all, because the panel was 3000px down the page. The
  // operator had to scroll to the very bottom to discover the code they were
  // supposed to act on.
  return <Drawer title={t('loginDrawerTitle', { name: provider.name.default })} onClose={() => { void cancel(); }} testId="login-drawer">
    <p className="hint">{t('loginDrawerHint')}</p>

    {phase === 'starting' && <p className="hint" role="status"><LoaderCircle size={15} className="spin" /> {t('loginStarting')}</p>}

    {phase === 'waiting' && start && <>
      {/* Three shapes, one at a time: a QR to scan, a short code to type, or a
          link to open. Rendering more than one would leave the operator guessing
          which to do. */}
      {qrSrc
        ? <div className="login-qr" data-testid="login-qr">
          <img src={qrSrc} alt={t('loginQrAlt')} width={200} height={200} />
          <span className="hint">{t('loginQrHint')}</span>
        </div>
        : userCode
          ? <div className="login-code" data-testid="login-user-code">
            <span className="hint">{t('loginUserCode')}</span>
            <code>{sanitize(userCode)}</code>
          </div>
          : null}
      {(start.authorize_url || qrSrc === null) && start.authorize_url && <a className="button button-primary" href={start.authorize_url} target="_blank" rel="noreferrer noopener" data-testid="login-authorize">
        <ExternalLink size={15} />{t('loginOpenAuthorize')}
      </a>}
      <p className="hint">{sanitize(start.instruction ?? '')}</p>
      <p className="hint" role="status"><LoaderCircle size={14} className="spin" /> {t('loginWaiting')}</p>
    </>}

    {phase === 'authorized' && <p className="notice notice-success" role="status" data-testid="login-authorized">{t('loginAuthorized')}</p>}
    {phase === 'failed' && <>
      {error ? <ErrorNotice error={error} retry={() => { setError(null); setPhase('starting'); }} /> : <p className="notice notice-error">{t('loginFailed')}</p>}
    </>}
    {Boolean(error) && phase === 'waiting' && <p className="hint" role="status">{t('loginTransient')}</p>}

    <div className="actions">
      <button className="button" data-testid="login-cancel" onClick={() => { void cancel(); }}>{t('cancel')}</button>
    </div>
  </Drawer>;
}
