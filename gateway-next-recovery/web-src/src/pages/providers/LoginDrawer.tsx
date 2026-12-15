import { useEffect, useRef, useState } from 'react';
import { AlertCircle, CheckCircle2, ExternalLink, LoaderCircle } from 'lucide-react';
import { api, ApiError } from '../../lib/api';
import { usePreferences } from '../../components/Preferences';
import { describeErrorCode } from '../../i18n/errors';
import type { Language } from '../../lib/preferences';
import type { Translator } from '../../i18n';
import { ErrorNotice, Field } from '../../components/UI';
import { Drawer } from '../../components/Drawer';
import { sanitize } from '../../lib/format';
import type { LoginStart, PresetStart, Provider, SubscriptionAccount } from '../../lib/types';

export interface LoginDrawerProps {
  provider: Provider;
  /** Stable method id when the platform offers more than one. */
  method?: string;
  /** Account name, prefilled from the platform. */
  name: string;
  connectionId?: string;
  onClose: () => void;
  onAuthorized: (account?: SubscriptionAccount) => void;
  /**
   * The platform refused the driven flow. Offer the credential form instead of a
   * retry button, because retrying cannot change the answer.
   */
  onUseManual?: () => void;
}

type Phase = 'starting' | 'waiting' | 'authorized' | 'failed';

/**
 * Turn a failed call into one sentence for the operator.
 *
 * Shares the mapping `ErrorNotice` uses, so the same code reads the same way wherever
 * it surfaces. Kept as a plain function because the paste form needs the sentence
 * *inline* — a full notice block inside the form would push the field it refers to out
 * of view on a phone.
 */
function describeFailure(failure: unknown, language: Language, t: Translator): string {
  if (failure instanceof ApiError) {
    return describeErrorCode(failure.code, language) ?? t(failure.kind, { status: failure.status });
  }
  return failure instanceof Error ? failure.message : t('error');
}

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
export function LoginDrawer({ provider, method, name, connectionId, onClose, onAuthorized, onUseManual }: LoginDrawerProps) {
  const { t, language } = usePreferences();
  const [phase, setPhase] = useState<Phase>('starting');
  const [start, setStart] = useState<LoginStart | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [savedAccount, setSavedAccount] = useState<SubscriptionAccount>();
  const binding = savedAccount?.connection_sync?.connections.find(entry => entry.connection_id === connectionId);
  const modelSync = binding?.status === 'bound' ? savedAccount?.model_sync : null;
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
  const chosenMethod = provider.methods?.find(candidate => candidate.id === method);
  const loginKind = chosenMethod?.kind ?? provider.login;
  const oauth = loginKind === 'oauth';
  /**
   * Inputs the method declares (magpie's `prompts`): an enterprise host name, a
   * PAT. They are collected *before* the flow starts and ride on the start request
   * as `inputs`, exactly as magpie hands them to `authorize(inputs)`. A method with
   * prompts shows a form first; the flow only begins once every field is answered.
   */
  const prompts = chosenMethod?.prompts ?? [];
  const [promptAnswers, setPromptAnswers] = useState<Record<string, string>>({});
  /** Set when the operator submits the prompt form; the flow starts only then. */
  const [promptsSubmitted, setPromptsSubmitted] = useState(false);
  const promptsReady = prompts.every(prompt => (promptAnswers[prompt.key] ?? '').trim().length > 0);
  const awaitingPrompts = prompts.length > 0 && !promptsSubmitted;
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
  const passwordFlow = loginKind === 'password';
  const patFlow = method === 'pat';
  const [account, setAccount] = useState('');
  const [accountPassword, setAccountPassword] = useState('');
  const [passwordBusy, setPasswordBusy] = useState(false);

  /**
   * The pasted callback URL.
   *
   * A loopback flow redirects to `127.0.0.1:<port>`, which only reaches the gateway
   * when the browser is on the same machine. On a server, a phone, or in a container
   * the redirect dies on the operator's own loopback — but the address bar still holds
   * the whole callback. Pasting it back is how the reference implementations solve
   * this, and it lands on exactly the same completion path as a real redirect.
   *
   * Shown for loopback flows only: for any other flow there is no local redirect to
   * paste, so offering the field would be a dead end.
   */
  const [callbackUrl, setCallbackUrl] = useState('');
  const [pasteBusy, setPasteBusy] = useState(false);
  /** Reports that the paste was accepted but is not, on its own, the login. */
  const [pasteNote, setPasteNote] = useState<'received' | 'already' | null>(null);
  /** A refused paste. Kept apart from `error`: this one must not kill the flow. */
  const [pasteError, setPasteError] = useState<unknown>(null);
  /**
   * A non-fatal complaint from the poll.
   *
   * The server reports a transport failure while keeping the login alive — the
   * operator is probably still signing in. It arrives as `warning` on an otherwise
   * `pending` answer and used to be dropped on the floor: the drawer showed
   * "waiting…" for a flow whose every poll was failing, which reads as a hung login.
   */
  const [pollWarning, setPollWarning] = useState<string | null>(null);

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
    if ((!patFlow && !account.trim()) || !accountPassword || passwordBusy) return;
    setPasswordBusy(true);
    setError(null);
    try {
      const result = await api.startPlatformLogin({
        platform: provider.id,
        name,
        method,
        ...(connectionId ? { connection_id: connectionId } : {}),
        login_id: patFlow ? undefined : account.trim(),
        password: accountPassword,
      });
      // A password flow is the one shape that completes in the start request: the
      // response is an account, not a pending flow to poll.
      if ('account' in result) setSavedAccount(result.account);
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

  /**
   * Hand a pasted callback URL to the gateway.
   *
   * The exchange is still the poll's job — this only delivers the value. So success
   * here is *not* "you are logged in": the poll that is already running picks the
   * callback up and finishes the exchange. Saying so matters, because an operator who
   * sees a green tick at this point would close the drawer and lose the flow.
   *
   * A refused paste is reported *inside* this form and deliberately does not move the
   * drawer to `failed`. The login itself is still alive — the browser may yet arrive
   * on the local port, or the operator may paste the right address next — and
   * `failed` would tear down the flow, the poll, and the listener with it. The error
   * was previously set but never rendered, because `ErrorNotice` only appears in the
   * `failed` phase: the operator saw the button do nothing at all.
   */
  async function submitCallback() {
    if (!start || !callbackUrl.trim() || pasteBusy) return;
    setPasteBusy(true);
    setPasteError(null);
    try {
      const result = await api.submitLoginCallback(start.login_id, callbackUrl.trim());
      setPasteNote(result.status === 'already_received' ? 'already' : 'received');
      setCallbackUrl('');
    } catch (failure) {
      setPasteError(failure);
      setPasteNote(null);
    } finally {
      setPasteBusy(false);
    }
  }

  useEffect(() => {
    // A password flow completes inside its own request; nothing to start or poll.
    if (oauth || passwordFlow) return;
    // A method with prompts waits for the operator's answers before it starts.
    if (awaitingPrompts) { setPhase('waiting'); return; }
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
        const inputs = Object.fromEntries(
          prompts.map(prompt => [prompt.key, (promptAnswers[prompt.key] ?? '').trim()]),
        );
        const started = await api.startPlatformLogin({
          platform: provider.id, name, method, inputs, ...(connectionId ? { connection_id: connectionId } : {}),
        });
        if (cancelled || generation.current !== mine) return;
        // A driven flow (no password supplied) cannot be the authorized shape —
        // that is returned only by the password path above. Exclude it explicitly
        // rather than requiring `login_id`, so an older/mock payload is still
        // rendered while we wait for a poll to tell us what happened.
        if (!('account' in started)) setStart(started as LoginStart);
        else {
          // An enterprise PAT exchanges inside the start request: it is already done.
          setSavedAccount(started.account);
          setPhase('authorized');
          return;
        }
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
    // promptAnswers is read at submit time; the effect re-runs on the submit flag,
    // not on every keystroke (which would restart a live flow mid-typing).
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [provider.id, method, name, connectionId, oauth, passwordFlow, awaitingPrompts, promptsSubmitted]);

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
        // A pending answer carrying a warning means the poll failed but the login is
        // still live. Showing it is the difference between "still waiting" and "this
        // is silently broken"; clearing it on a clean poll keeps a stale complaint
        // from outliving the blip it described.
        setPollWarning(state.status === 'pending' ? state.warning ?? null : null);
        if (state.status === 'authorized') {
          setSavedAccount(state.account);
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
    if (succeeded) authorized.current(savedAccount);
    onClose();
  }

  // A 4xx from the platform's own authorization endpoint is a permanent answer, not
  // a transient one. It is the one failure where the operator must change what they
  // are doing rather than try again.
  const platformRefused = phase === 'failed' && error instanceof Error
    && /LOGIN_REFUSED_BY_PLATFORM|LOGIN_FLOW_UNSUPPORTED|LOGIN_LOOPBACK_UNAVAILABLE/.test(error.message);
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
              : awaitingPrompts
                ? t('loginPromptStep')
                : passwordFlow
                  ? t(patFlow ? 'loginPatStep' : 'loginPasswordStep')
                  : t('loginStepTitle')}
      </div>

      {/* The method's declared inputs (an enterprise host, a PAT). Collected before
          the flow starts; the answers ride on the start request as `inputs`. */}
      {awaitingPrompts && phase !== 'authorized' && phase !== 'failed' && <form
        className="login-step-body"
        data-testid="login-prompt-form"
        onSubmit={event => { event.preventDefault(); if (promptsReady) setPromptsSubmitted(true); }}
      >
        {prompts.map(prompt => <Field key={prompt.key} label={prompt.label.translations?.['zh-CN'] ?? prompt.label.default}>
          <input
            data-testid={`login-prompt-${prompt.key}`}
            type={prompt.kind === 'password' ? 'password' : 'text'}
            value={promptAnswers[prompt.key] ?? ''}
            onChange={event => setPromptAnswers(answers => ({ ...answers, [prompt.key]: event.target.value }))}
            placeholder={prompt.placeholder ?? undefined}
            autoComplete="off"
            spellCheck={false}
            required
          />
        </Field>)}
        <button type="submit" className="button button-primary" data-testid="login-prompt-submit" disabled={!promptsReady}>
          {t('loginSignIn')}
        </button>
      </form>}

      {/* Password flow: the platform publishes an RSA key, so the gateway can
          exchange these two fields for a session. */}
      {passwordFlow && phase !== 'authorized' && <form
        className="login-step-body"
        data-testid="login-password-form"
        onSubmit={event => { event.preventDefault(); void submitPassword(); }}
      >
        <p className="hint">{t(patFlow ? 'loginPatHint' : 'loginPasswordHint')}</p>
        {!patFlow && <Field label={t('loginAccount')}>
          <input
            data-testid="login-account"
            value={account}
            onChange={event => setAccount(event.target.value)}
            autoComplete="username"
            spellCheck={false}
            required
          />
        </Field>}
        <Field label={patFlow ? t('loginPat') : t('loginPassword')}>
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
          disabled={(!patFlow && !account.trim()) || !accountPassword || passwordBusy}
        >
          {passwordBusy ? t('saving') : t('loginSignIn')}
        </button>
        <p className="hint">{t(patFlow ? 'loginPatNotStored' : 'loginPasswordNotStored')}</p>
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
            //
            // A loopback flow says something else. It has no code to type, but it does
            // have a callback to hand over, and the generic wording ("nothing to enter
            // here, just finish on the page") sat directly above the paste field that
            // asks for exactly that — two contradictory instructions on one screen.
            : <div className="login-code login-code-empty" data-testid="login-no-code">
              <span className="hint">{start.detail?.loopback ? t('loginLoopbackNoCode') : t('loginNoCodeNeeded')}</span>
            </div>}
        {start.authorize_url && <a className="button button-primary" href={start.authorize_url} target="_blank" rel="noreferrer noopener" data-testid="login-authorize">
          <ExternalLink size={15} />{t('loginOpenAuthorize')}
        </a>}
        {/* A loopback login only works when the browser and the gateway are the same
            machine: the platform redirects to `127.0.0.1:<port>`, which on a phone or
            another computer is *that* machine's loopback, not the gateway's. Saying so
            up front is the difference between "the login is broken" and "you are on the
            wrong device". */}
        {start.detail?.loopback && <p className="hint hint-warn" data-testid="login-loopback">
          {t('loginLoopbackHint')}
          {typeof start.detail.redirect_uri === 'string' && <code className="login-loopback-uri">{sanitize(start.detail.redirect_uri)}</code>}
        </p>}
        {/* The way out when the browser is not on the gateway's machine. The platform
            redirects to a loopback address that only exists on the operator's own
            computer, so the redirect cannot arrive here — but the address bar still
            holds it. Pasting the whole URL delivers it into the same completion path a
            real redirect uses, which is what the reference implementations do. */}
        {start.detail?.loopback && <form
          className="login-paste"
          data-testid="login-paste-form"
          onSubmit={event => { event.preventDefault(); void submitCallback(); }}
        >
          <label className="hint" htmlFor="login-callback-url">{t('loginPasteLabel')}</label>
          <div className="login-paste-row">
            <input
              id="login-callback-url"
              data-testid="login-callback-url"
              value={callbackUrl}
              onChange={event => { setCallbackUrl(event.target.value); setPasteNote(null); }}
              placeholder={t('loginPastePlaceholder')}
              spellCheck={false}
              autoComplete="off"
            />
            <button type="submit" className="button button-small" data-testid="login-paste-submit" disabled={!callbackUrl.trim() || pasteBusy}>
              {pasteBusy ? t('saving') : t('loginPasteSubmit')}
            </button>
          </div>
          {/* Delivering the callback is not the same as being logged in: the running
              poll still has to exchange it. Saying "received, finishing" keeps the
              operator from closing the drawer on a half-finished login. */}
          {pasteNote && <p className="hint" data-testid="login-paste-note">
            {pasteNote === 'already' ? t('loginPasteAlready') : t('loginPasteReceived')}
          </p>}
          {/* Inline, next to the field that caused it, and the flow stays alive: the
              browser may still arrive, or the next paste may be the right address.
              Reuses the same code→sentence mapping as `ErrorNotice`, so an operator
              sees the same wording for the same failure wherever it is reported. */}
          {pasteError !== null && <p className="hint login-paste-error" role="alert" data-testid="login-paste-error">
            <AlertCircle size={13} />
            <span>{describeFailure(pasteError, language, t)}</span>
          </p>}
        </form>}
      </div>}
    </div>

    {/* One status line, always present, in the operator's language. The backend's
        `instruction` is English prose written for a machine log; showing it next to a
        Chinese interface was the other visible inconsistency.
        Hidden once the flow succeeded: the step title already says so, and repeating
        it in two places is what made the window look unfinished. */}
    {phase !== 'authorized' && <p className={`login-status${phase === 'failed' ? ' login-status-failed' : ''}`} role="status" data-testid="login-status">
      {phase === 'starting' && <><LoaderCircle size={14} className="spin" /> {t('loginStarting')}</>}
      {phase === 'waiting' && (awaitingPrompts
        ? t('loginPromptHint')
        : passwordFlow
          ? t('loginStatusPassword')
          : oauth
            ? t('loginStatusCode')
            : <><LoaderCircle size={14} className="spin" /> {start?.detail?.loopback ? t('loginLoopbackWaiting') : t('loginWaiting')}</>)}
      {phase === 'failed' && t('loginStatusFailed')}
      {/* A poll that failed but left the login alive. Shown on the status line because
          it describes the line it sits under: the drawer says "waiting" while every
          poll is erroring, which without this reads as a hung rather than a degraded
          login. Cleared as soon as a poll comes back clean. */}
      {phase === 'waiting' && pollWarning && <span className="login-status-warn" data-testid="login-poll-warning">{sanitize(pollWarning)}</span>}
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

    {/* An account can be stored while its model list is not refreshed. Say both
        things: a green "authorized" beside an empty model list otherwise reads as
        "the models are gone", which is the complaint this panel exists to answer. */}
    {phase === 'authorized' && !oauth && connectionId && binding?.status !== 'bound' &&
      <p className="hint hint-warn" role="status">{t('loginBindingFailed')}</p>}
    {phase === 'authorized' && modelSync && <p className="hint" role="status" data-testid="login-model-sync">
      {modelSync.status === 'synced'
        ? t('loginModelsSynced', { count: modelSync.model_count })
        : modelSync.error_code
          ? t('loginModelsFailed', { code: describeErrorCode(modelSync.error_code, language) ?? sanitize(modelSync.error_code) })
          : t('loginModelsKept', { count: modelSync.model_count })}
    </p>}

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
