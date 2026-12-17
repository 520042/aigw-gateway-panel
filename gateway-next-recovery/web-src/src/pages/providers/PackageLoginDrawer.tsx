import { useEffect, useRef, useState } from 'react';
import { AlertCircle, CheckCircle2, ExternalLink, LoaderCircle } from 'lucide-react';
import { api, ApiError } from '../../lib/api';
import { usePreferences } from '../../components/Preferences';
import { describeErrorCode } from '../../i18n/errors';
import { Drawer } from '../../components/Drawer';
import { Field } from '../../components/UI';
import { sanitize } from '../../lib/format';
import type { RuntimePrompt } from '../../lib/providers';
import type { Language } from '../../lib/preferences';
import type { Translator } from '../../i18n';
import type { SubscriptionAccount } from '../../lib/types';

export interface PackageLoginDrawerProps {
  packageId: string;
  providerId: string;
  connectionId?: string;
  providerName: string;
  methodIndex: number;
  methodType: 'api' | 'oauth';
  methodLabel: string;
  prompts: RuntimePrompt[];
  onClose: () => void;
  onAuthorized: () => void;
}

type Phase = 'form' | 'starting' | 'waiting' | 'authorized' | 'failed';

const POLL_INTERVAL_MS = 3000;

function failureText(failure: unknown, language: Language, t: Translator): string {
  if (failure instanceof ApiError) {
    return describeErrorCode(failure.code, language) ?? failure.message;
  }
  return failure instanceof Error ? failure.message : t('error');
}

/**
 * Drive one sign-in that belongs to an installed package (magpie
 * `auth.methods[]`), without going through the catalogue.
 *
 * Two shapes, because packages declare two:
 *  - `api`  — the package asks for a key (+prompts); the gateway stores it as the
 *             account its `auth.loader` will read (`{type:"api",key}`).
 *  - `oauth` — the package's own `authorize`/`callback` run in the isolated Node
 *             host; the console opens the page it returned and polls the gateway
 *             until the package reports success.
 *
 * This is what makes the login buttons on community plugins work: before it, a
 * package whose provider id was not in the first-party catalogue rendered a dead
 * button and said there was no implementation.
 */
export function PackageLoginDrawer({
  packageId, providerId, connectionId, providerName, methodIndex, methodType, methodLabel, prompts, onClose, onAuthorized,
}: PackageLoginDrawerProps) {
  const { t, language } = usePreferences();
  const [phase, setPhase] = useState<Phase>(methodType === 'api' ? 'form' : 'starting');
  /** A method with prompts collects them first; the package's authorize needs them. */
  const [started, setStarted] = useState(methodType === 'api' || prompts.length === 0);
  const [key, setKey] = useState('');
  const [answers, setAnswers] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const [loginId, setLoginId] = useState<string | null>(null);
  /** The package's flow asks the operator to paste a code back. */
  const [codeMode, setCodeMode] = useState(false);
  const [code, setCode] = useState('');
  const [codeBusy, setCodeBusy] = useState(false);
  const [codeNote, setCodeNote] = useState(false);
  const [url, setUrl] = useState<string | null>(null);
  const [instructions, setInstructions] = useState('');
  const [savedAccount, setSavedAccount] = useState<SubscriptionAccount>();
  const savedName = savedAccount?.name;
  const binding = savedAccount?.connection_sync?.connections.find(entry => entry.connection_id === connectionId);
  const bound = binding?.status === 'bound';
  const modelSync = bound ? binding.model_sync : null;
  const syncedModels = modelSync?.status === 'synced' ? modelSync.model_count ?? 0 : 0;
  const generation = useRef(0);
  const timer = useRef<number | null>(null);
  const authorized = useRef(onAuthorized);
  authorized.current = onAuthorized;

  const ready = key.trim().length > 0 && prompts.every(prompt => (answers[prompt.key] ?? '').trim().length > 0);
  const promptsReady = prompts.every(prompt => (answers[prompt.key] ?? '').trim().length > 0);

  function close() {
    generation.current += 1;
    if (timer.current !== null) window.clearTimeout(timer.current);
    if (loginId && (phase === 'waiting' || phase === 'starting')) {
      // Abandoning the drawer must not leave a host process polling forever.
      void api.cancelPackageLogin(loginId).catch(() => undefined);
    }
    onClose();
  }

  async function submitKey() {
    if (!ready || busy) return;
    setBusy(true);
    setError(null);
    try {
      const account = await api.savePackageAccount(packageId, {
        provider_id: providerId, method_index: methodIndex, key: key.trim(), inputs: answers,
        ...(connectionId ? { connection_id: connectionId } : {}),
      });
      setSavedAccount(account);
      setPhase('authorized');
      authorized.current();
    } catch (failure) {
      setError(failure);
      setPhase('failed');
    } finally {
      setBusy(false);
    }
  }

  async function submitCode() {
    if (!loginId || !code.trim() || codeBusy) return;
    setCodeBusy(true);
    setError(null);
    try {
      await api.submitPackageLoginCode(loginId, code.trim());
      setCodeNote(true);
    } catch (failure) {
      setError(failure);
    } finally {
      setCodeBusy(false);
    }
  }

  useEffect(() => {
    if (methodType !== 'oauth' || !started) return;
    let cancelled = false;
    void (async () => {
      try {
        const flow = await api.startPackageLogin(packageId, {
          provider_id: providerId, method_index: methodIndex, inputs: answers,
          ...(connectionId ? { connection_id: connectionId } : {}),
        });
        if (cancelled) return;
        setLoginId(flow.login_id);
        setUrl(flow.url);
        setInstructions(flow.instructions);
        setCodeMode(flow.method === 'code');
        setPhase('waiting');
      } catch (failure) {
        if (cancelled) return;
        setError(failure);
        setPhase('failed');
      }
    })();
    return () => { cancelled = true; };
    // Answers are read once when the flow starts; a re-render must not restart it.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [packageId, providerId, connectionId, methodIndex, methodType, started]);

  useEffect(() => {
    if (phase !== 'waiting' || !loginId) return;
    const mine = generation.current;
    let stopped = false;
    const tick = async () => {
      if (stopped || generation.current !== mine) return;
      try {
        const state = await api.pollPackageLogin(loginId);
        if (stopped || generation.current !== mine) return;
        if (state.status === 'authorized') {
          setPhase('authorized');
          setSavedAccount(state.account ?? undefined);
          authorized.current();
          return;
        }
        if (state.status === 'failed') {
          setError(state.error ?? 'PACKAGE_LOGIN_FAILED');
          setPhase('failed');
          return;
        }
      } catch (failure) {
        if (stopped || generation.current !== mine) return;
        if (failure instanceof ApiError && failure.status === 404) {
          setError(failure);
          setPhase('failed');
          return;
        }
        // A transport blip is not the sign-in's answer; keep polling.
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
  }, [phase, loginId]);

  const localBrowserOnly = phase === 'failed' && typeof error === 'string'
    && /spawn|chrome|edge|browser|ERR_ACCESS_DENIED|child.process/i.test(error);

  const promptFields = prompts.map(prompt => <Field key={prompt.key} label={prompt.message || prompt.key}>
    {prompt.options?.length
      ? <select value={answers[prompt.key] ?? ''}
        onChange={event => setAnswers(current => ({ ...current, [prompt.key]: event.target.value }))} required>
        <option value="">—</option>
        {prompt.options.map(option => <option key={option.value} value={option.value}>
          {option.label}{option.hint ? ` · ${option.hint}` : ''}
        </option>)}
      </select>
      : <input type={prompt.kind === 'password' ? 'password' : 'text'}
        value={answers[prompt.key] ?? ''}
        onChange={event => setAnswers(current => ({ ...current, [prompt.key]: event.target.value }))}
        placeholder={prompt.placeholder || undefined} autoComplete="off" spellCheck={false} required />}
  </Field>);

  return <Drawer title={t('loginDrawerTitle', { name: providerName })} onClose={close} testId="package-login-drawer">
    <div className="login-step" data-testid="package-login-step">
      <div className="login-step-title">
        {phase === 'authorized'
          ? <><CheckCircle2 size={15} /> {t('loginAuthorized')}</>
          : phase === 'failed'
            ? <><AlertCircle size={15} /> {t('loginFailed')}</>
            : phase === 'form' || phase === 'starting'
              ? t(methodType === 'api' ? 'packageLoginKeyStep' : started ? 'packageLoginStarting' : 'loginPromptStep')
              : t('packageLoginWaiting')}
      </div>

      {methodType === 'api' && (phase === 'form' || phase === 'failed') && <form className="login-step-body stack"
        onSubmit={event => { event.preventDefault(); void submitKey(); }}>
        <p className="hint">{t('packageLoginApiHint')}</p>
        <Field label={t('packageLoginKeyLabel')}>
          <input type="password" value={key} onChange={event => setKey(event.target.value)}
            placeholder={t('packageLoginKeyPlaceholder', { label: methodLabel })}
            autoComplete="new-password" spellCheck={false} required />
        </Field>
        {promptFields}
        <div className="actions">
          <button type="submit" className="button button-primary" disabled={!ready || busy}>
            {busy && <LoaderCircle size={14} className="spin" />}
            {t(busy ? 'working' : connectionId ? 'packageLoginSaveAndBind' : 'packageLoginSaveKey')}
          </button>
          <button type="button" className="button" onClick={close}>{t('cancel')}</button>
        </div>
      </form>}

      {methodType === 'oauth' && !started && phase !== 'failed' && <form className="login-step-body stack"
        data-testid="package-login-prompts"
        onSubmit={event => { event.preventDefault(); if (promptsReady) setStarted(true); }}>
        <p className="hint">{t('loginPromptHint')}</p>
        {promptFields}
        <div className="actions">
          <button type="submit" className="button button-primary" disabled={!promptsReady}>
            {t('packageLoginContinue')}
          </button>
          <button type="button" className="button" onClick={close}>{t('cancel')}</button>
        </div>
      </form>}

      {methodType === 'oauth' && started && (phase === 'starting' || phase === 'waiting') && <div className="login-step-body stack">
        <p className="hint">{t('packageLoginWaitingHint')}</p>
        {url && <a className="button" href={url} target="_blank" rel="noreferrer noopener" data-testid="package-login-open">
          <ExternalLink size={14} />{t('packageLoginOpenPage')}
        </a>}
        {instructions && <p className="hint">{sanitize(instructions)}</p>}
        {codeMode && <form className="stack" data-testid="package-login-code"
          onSubmit={event => { event.preventDefault(); void submitCode(); }}>
          <Field label={t('packageLoginCodeLabel')}>
            <input value={code} onChange={event => setCode(event.target.value)}
              placeholder={t('packageLoginCodePlaceholder')} autoComplete="off" spellCheck={false} />
          </Field>
          <div className="actions">
            <button type="submit" className="button button-secondary" disabled={!code.trim() || codeBusy}>
              {t(codeBusy ? 'working' : 'packageLoginCodeSubmit')}
            </button>
            {codeNote && <span className="hint" role="status">{t('packageLoginCodeSubmitted')}</span>}
          </div>
        </form>}
        <div className="actions">
          <button type="button" className="button" onClick={close}>{t('cancel')}</button>
        </div>
      </div>}

      {phase === 'authorized' && <div className="login-step-body stack">
        <p className="hint">{savedName
          ? (syncedModels > 0
              ? t('packageLoginSavedSynced', { name: savedName, count: syncedModels })
              : t('packageLoginSaved', { name: savedName }))
          : (syncedModels > 0
              ? t('packageLoginSavedSyncedShort', { count: syncedModels })
              : t('packageLoginSavedShort'))}</p>
        {bound && <p className="hint">{t('packageLoginBound')}</p>}
        {!bound && <p className="hint hint-warn" role="status">{t(connectionId ? 'loginBindingFailed' : 'packageLoginNoConnection')}</p>}
        {modelSync?.status === 'failed' && <p className="hint hint-warn">{t('packageLoginSyncFailed')}</p>}
        <div className="actions">
          <button type="button" className="button button-primary" onClick={close}>{t('close')}</button>
        </div>
      </div>}

      {phase === 'failed' && <div className="login-step-body stack">
        {localBrowserOnly
          ? <p className="hint hint-warn">{t('packageLoginLocalBrowser')}</p>
          : <p className="hint hint-warn" role="alert">{
              typeof error === 'string'
                ? describeErrorCode(error, language) ?? error
                : failureText(error, language, t)
            }</p>}
        <div className="actions">
          <button type="button" className="button" onClick={close}>{t('close')}</button>
        </div>
      </div>}
    </div>
  </Drawer>;
}
