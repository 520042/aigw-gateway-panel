import { useEffect, useRef, useState } from 'react';
import { AlertCircle, CheckCircle2, ExternalLink, LoaderCircle } from 'lucide-react';
import { api } from '../../lib/api';
import { usePreferences } from '../../components/Preferences';
import { ErrorNotice, Field } from '../../components/UI';
import { Drawer } from '../../components/Drawer';
import { sanitize } from '../../lib/format';
import type { LoginStart, PresetStart, Provider } from '../../lib/types';

export interface LoginDrawerProps {
  provider: Provider;
  /** Account name, prefilled from the platform. */
  name: string;
  onClose: () => void;
  onAuthorized: () => void;
  /**
   * The platform refused the driven flow. Offer the credential form instead of a
   * retry button, because retrying cannot change the answer.
   */
  onUseManual?: () => void;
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
export function LoginDrawer({ provider, name, onClose, onAuthorized, onUseManual }: LoginDrawerProps) {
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
  /**
   * The authorization-code flow, used when the catalogue says `login = "oauth"`.
   *
   * This is a different shape from a device/QR login: the operator opens the
   * platform's own authorize page, signs in there, and the platform displays a code
   * that has to be pasted back. There is no poll to run, because the code is the
   * completion signal.
   *
   * It used to be unreachable from here: `login::start` only accepts `device` and
   * `qr`, so every `oauth` platform (sub-claude, sub-codex) answered
   * `LOGIN_FLOW_UNSUPPORTED` the moment the operator clicked log in — the flow that
   * actually works lived only in a page that is no longer in the navigation.
   */
  const oauth = provider.login === 'oauth';
  const [preset, setPreset] = useState<PresetStart | null>(null);
  const [presetCode, setPresetCode] = useState('');
  const [presetBusy, setPresetBusy] = useState(false);

  /**
   * Password flow: the platform publishes an RSA key, so the gateway can exchange an
   * account password for a session with no captcha and no browser.
   *
   * This is the only flow in the catalogue that handles a password. It is sent once,
   * encrypted by the gateway, and never stored — what the vault keeps is the session
   * token the platform returns. The form starts in `starting` and moves to `waiting`
   * only when both fields are filled, so there is nothing to poll and no code to
   * read: the submit *is* the completion.
   */
  const passwordFlow = provider.login === 'password';
  const [account, setAccount] = useState('');
  const [accountPassword, setAccountPassword] = useState('');
  const [passwordBusy, setPasswordBusy] = useState(false);

  useEffect(() => {
    // A password flow has nothing to start until the operator types. Leaving the
    // phase at `starting` would show a spinner for a request that was never sent.
    if (!oauth && !passwordFlow) return;
    if (passwordFlow) { setPhase('waiting'); return; }
    let cancelled = false;
    void (async () => {
      try {
        const started = await api.startPresetAuthorization({ platform: provider.id, name });
        if (cancelled) return;
        setPreset(started);
        setPhase('waiting');
      } catch (failure) {
        if (cancelled) return;
        setError(failure);
        setPhase('failed');
      }
    })();
    return () => { cancelled = true; };
  }, [oauth, passwordFlow, provider.id, name]);

  async function submitPassword() {
    if (!account.trim() || !accountPassword || passwordBusy) return;
    setPasswordBusy(true);
    setError(null);
    try {
      await api.startPlatformLogin({
        platform: provider.id,
        name,
        login_id: account.trim(),
        password: accountPassword,
      });
      // The password is dropped from component state the moment the exchange
      // finishes, whether it worked or not.
      setAccountPassword('');
      setPhase('authorized');
    } catch (failure) {
      setAccountPassword('');
      setError(failure);
      setPhase('failed');
    } finally {
      setPasswordBusy(false);
    }
  }

  async function finishPreset() {
    if (!preset || !presetCode.trim() || presetBusy) return;
    setPresetBusy(true);
    try {
      await api.completePresetAuthorization({ authorization_id: preset.authorization_id, code: presetCode.trim() });
      setPhase('authorized');
    } catch (failure) {
      setError(failure);
    } finally {
      setPresetBusy(false);
    }
  }

  useEffect(() => {
    // A password flow completes inside its own request; nothing to start or poll.
    if (oauth || passwordFlow) return;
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
  }, [provider.id, name, oauth, passwordFlow]);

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
    // A successful login stays on screen until the operator dismisses it, so closing
    // is where the account list is refreshed. Doing it the moment the poll reported
    // `authorized` made the drawer vanish instantly — for a flow that completes in one
    // request (web-glm's guest token) the whole window disappeared on click, which
    // reads as "nothing happened" even though an account had just been created.
    const succeeded = phase === 'authorized';
    if (!succeeded && start) {
      // A failed cancel must not clear the id: the operator would lose the ability
      // to retry cancelling or to keep waiting on a flow that is still live.
      try { await api.cancelPlatformLogin(start.login_id); } catch { /* keep the id */ }
    }
    if (succeeded) authorized.current();
    onClose();
  }

  // A 4xx from the platform's own authorization endpoint is a permanent answer, not
  // a transient one. It is the one failure where the operator must change what they
  // are doing rather than try again.
  const platformRefused = phase === 'failed' && error instanceof Error
    && /LOGIN_REFUSED_BY_PLATFORM|LOGIN_FLOW_UNSUPPORTED/.test(error.message);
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
    {/* The generic hint says the password never reaches the gateway — true for every
        flow except the password one, where the password is exactly what it handles.
        Showing both at once was a contradiction on the same screen.

        It also goes away once the flow is done: an authorized guest login (web-glm)
        never opens a page, so telling the operator "the gateway will open the
        platform's authorization page" next to "already authorized" described a step
        that had not happened and never would. */}
    {!passwordFlow && phase !== 'authorized' && <p className="hint">{t('loginDrawerHint')}</p>}

    {/* One layout for every flow.
        Measured 2026-11-22: the six windows rendered 3 different shapes — Cline /
        MiniMax / Kiro had a code block, WorkBuddy / Qoder had none (their authorize
        URL is the platform home, so there is no code to show), and Loomy had only a
        form. The heights and the element sets differed, so the same feature looked
        like three different ones.
        Every flow now has the same skeleton: `login-step` (whatever the operator has
        to do) + `login-status` (one line saying what is happening) + the shared
        actions row. Only the inside of `login-step` varies. */}
    <div className="login-step" data-testid="login-step">
      <div className="login-step-title">
        {phase === 'starting'
          ? t('loginStarting')
          : phase === 'authorized'
            ? <><CheckCircle2 size={15} /> {t('loginAuthorized')}</>
            : phase === 'failed'
              ? <><AlertCircle size={15} /> {t('loginFailed')}</>
              : passwordFlow
                ? t('loginPasswordStep')
                : t('loginStepTitle')}
      </div>

      {/* Password flow: the platform publishes an RSA key, so the gateway can
          exchange these two fields for a session. */}
      {passwordFlow && phase !== 'authorized' && <form
        className="login-step-body"
        data-testid="login-password-form"
        onSubmit={event => { event.preventDefault(); void submitPassword(); }}
      >
        <p className="hint">{t('loginPasswordHint')}</p>
        <Field label={t('loginAccount')}>
          <input
            data-testid="login-account"
            value={account}
            onChange={event => setAccount(event.target.value)}
            autoComplete="username"
            spellCheck={false}
            required
          />
        </Field>
        <Field label={t('loginPassword')}>
          <input
            data-testid="login-password"
            type="password"
            value={accountPassword}
            onChange={event => setAccountPassword(event.target.value)}
            autoComplete="current-password"
            required
          />
        </Field>
        <button
          type="submit"
          className="button button-primary"
          data-testid="login-password-submit"
          disabled={!account.trim() || !accountPassword || passwordBusy}
        >
          {passwordBusy ? t('saving') : t('loginSignIn')}
        </button>
        <p className="hint">{t('loginPasswordNotStored')}</p>
      </form>}

      {/* Authorization-code flow: open the platform's page, then paste the code it
          shows back. No poll runs — the code is the completion signal. */}
      {oauth && phase === 'waiting' && preset && <div className="login-step-body" data-testid="login-preset">
        <p className="hint">{t('loginPresetCodeHint')}</p>
        <a className="button button-primary" href={preset.authorization_url} target="_blank" rel="noreferrer noopener" data-testid="login-authorize">
          <ExternalLink size={15} />{t('loginOpenAuthorize')}
        </a>
        <Field label={t('loginPasteCode')}>
          <input data-testid="login-preset-code" value={presetCode} onChange={event => setPresetCode(event.target.value)} placeholder={t('loginPasteCodePlaceholder')} autoComplete="off" spellCheck={false} />
        </Field>
        <button type="button" className="button button-primary" data-testid="login-preset-complete" onClick={() => { void finishPreset(); }} disabled={!presetCode.trim() || presetBusy}>
          {presetBusy ? t('saving') : t('loginComplete')}
        </button>
        <p className="hint">{sanitize(preset.redirect_uri)}</p>
      </div>}

      {/* Device / QR flows. The capability block is always rendered — with a code, a
          QR, or an explicit "this platform shows no code" line — so every window has
          the same vertical rhythm instead of collapsing to nothing. */}
      {!oauth && !passwordFlow && phase === 'waiting' && start && <div className="login-step-body" data-testid="login-device">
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
            // A platform whose authorize URL carries no code (WorkBuddy, Qoder) still
            // gets this slot, saying so. Omitting it made those two windows 54px
            // shorter than the others and they read as a different screen.
            : <div className="login-code login-code-empty" data-testid="login-no-code">
              <span className="hint">{t('loginNoCodeNeeded')}</span>
            </div>}
        {start.authorize_url && <a className="button button-primary" href={start.authorize_url} target="_blank" rel="noreferrer noopener" data-testid="login-authorize">
          <ExternalLink size={15} />{t('loginOpenAuthorize')}
        </a>}
      </div>}
    </div>

    {/* One status line, always present, in the operator's language. The backend's
        `instruction` is English prose written for a machine log; showing it next to a
        Chinese interface was the other visible inconsistency.
        Hidden once the flow succeeded: the step title already says so, and repeating
        it in two places is what made the window look unfinished. */}
    {phase !== 'authorized' && <p className={`login-status${phase === 'failed' ? ' login-status-failed' : ''}`} role="status" data-testid="login-status">
      {phase === 'starting' && <><LoaderCircle size={14} className="spin" /> {t('loginStarting')}</>}
      {phase === 'waiting' && (passwordFlow
        ? t('loginStatusPassword')
        : oauth
          ? t('loginStatusCode')
          : <><LoaderCircle size={14} className="spin" /> {t('loginWaiting')}</>)}
      {phase === 'failed' && t('loginStatusFailed')}
    </p>}

    {phase === 'failed' && <>
      {error && <ErrorNotice error={error} retry={() => { setError(null); setPhase(passwordFlow ? 'waiting' : 'starting'); }} />}
      {/* The failure that matters most is the platform refusing this flow
          altogether: no retry will help, and the operator needs to know the
          alternative exists. Offering only "retry" left them looping on a request
          the platform had already rejected. */}
      {platformRefused && <div className="login-alternative" data-testid="login-alternative">
        <p className="hint">{t('loginUseManualInstead')}</p>
        <button type="button" className="button" data-testid="login-switch-manual" onClick={() => {
          // Cancel the dead flow, then hand control back so the caller can open the
          // credential form for this same platform. Closing alone would drop the
          // operator back on the page with nothing to do next.
          void cancel();
          onUseManual?.();
        }}>
          {t('loginSwitchToManual')}
        </button>
      </div>}
    </>}
    {Boolean(error) && phase === 'waiting' && <p className="hint" role="status">{t('loginTransient')}</p>}

    <div className="actions">
      {/* On success the only sensible action is "done"; offering "cancel" for a flow
          that already finished names the wrong thing. */}
      <button
        className={phase === 'authorized' ? 'button button-primary' : 'button'}
        data-testid="login-cancel"
        onClick={() => { void cancel(); }}
      >
        {phase === 'authorized' ? t('loginDone') : t('cancel')}
      </button>
    </div>
  </Drawer>;
}
