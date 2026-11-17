import { useCallback, useEffect, useRef, useState } from 'react';
import { useMutation } from '@tanstack/react-query';
import { ExternalLink, UserCheck } from 'lucide-react';
import { api } from '../../lib/api';
import { queryClient, queryKeys } from '../../lib/queries';
import { usePreferences } from '../../components/Preferences';
import { usePageVisible } from '../../components/PageVisibility';
import { ErrorNotice, Field, SuccessNotice } from '../../components/UI';
import type { LoginPlatform, LoginStart } from '../../lib/types';

const platforms: { id: LoginPlatform; label: string }[] = [
  { id: 'workbuddy', label: 'WorkBuddy' },
  { id: 'cline', label: 'Cline' },
];

/**
 * Login for platforms whose own client protocol the gateway proxies.
 *
 * These are not generic OAuth endpoints: each platform has its own device or
 * redirect handshake, implemented server-side. The operator only opens the
 * authorize URL (and types the short code when the platform uses one); the
 * gateway does the exchange and stores the account. Which platforms exist is a
 * build-time fact, so the list is fixed rather than free text — naming an
 * unimplemented platform would hand credentials to the wrong host.
 */
export function PlatformLoginPanel({ onAuthorized }: { onAuthorized?: () => void }) {
  const { t } = usePreferences();
  const [platform, setPlatform] = useState<LoginPlatform>('workbuddy');
  const [name, setName] = useState('');
  const [start, setStart] = useState<LoginStart | null>(null);
  const [done, setDone] = useState(false);
  const [warning, setWarning] = useState<string | null>(null);
  const [polling, setPolling] = useState(false);
  const timer = useRef<number | null>(null);
  // A request that was in flight when the flow restarted must not schedule
  // another tick for the attempt it belonged to.
  const generation = useRef(0);
  const visible = usePageVisible();

  const stopPolling = useCallback(() => {
    generation.current += 1;
    if (timer.current !== null) {
      window.clearTimeout(timer.current);
      timer.current = null;
    }
    setPolling(false);
  }, []);

  useEffect(() => () => stopPolling(), [stopPolling]);

  const begin = useMutation({
    mutationFn: async () => api.startPlatformLogin({ platform, name: name.trim() }),
    onSuccess: result => {
      setStart(result);
      setDone(false);
      setWarning(null);
    },
  });

  const finish = useCallback((account: string) => {
    stopPolling();
    setDone(true);
    setStart(null);
    void queryClient.invalidateQueries({ queryKey: queryKeys.subscriptions });
    void queryClient.invalidateQueries({ queryKey: queryKeys.sources });
    onAuthorized?.();
    void account;
  }, [onAuthorized, stopPolling]);

  const tick = useCallback(async (id: string, generationAtStart: number) => {
    if (generation.current !== generationAtStart) return;
    try {
      const result = await api.pollPlatformLogin(id);
      if (generation.current !== generationAtStart) return;
      if (result.status === 'authorized') {
        finish(result.account?.id ?? '');
        return;
      }
      setWarning(result.warning ?? null);
      const delay = Math.max(result.poll_after_ms ?? 2000, 500);
      setPolling(true);
      timer.current = window.setTimeout(() => { void tick(id, generationAtStart); }, delay);
    } catch {
      if (generation.current !== generationAtStart) return;
      // A failed poll is not a failed login: the operator may still be finishing
      // it on the platform's page. Keep the flow alive and retry on a slow tick.
      setWarning(t('platformLoginPollFailed'));
      timer.current = window.setTimeout(() => { void tick(id, generationAtStart); }, 5000);
    }
  }, [finish, t]);

  useEffect(() => {
    if (!start || done || !visible) return;
    const generationAtStart = generation.current;
    void tick(start.login_id, generationAtStart);
    return () => {
      if (timer.current !== null) {
        window.clearTimeout(timer.current);
        timer.current = null;
      }
    };
  }, [start, done, visible, tick]);

  const cancel = useMutation({
    mutationFn: async () => (start ? api.cancelPlatformLogin(start.login_id) : undefined),
    onSettled: () => { stopPolling(); setStart(null); },
  });

  return <section className="panel" data-testid="platform-login-panel">
    <h2><UserCheck size={18} />{t('platformLoginTitle')}</h2>
    <p className="hint">{t('platformLoginHint')}</p>
    <div className="runtime-grid">
      <Field label={t('platformLoginPlatform')}>
        <select data-testid="platform-login-platform" value={platform} onChange={event => {
          setPlatform(event.target.value as LoginPlatform);
          setStart(null);
          setDone(false);
          stopPolling();
        }} disabled={Boolean(start)}>
          {platforms.map(item => <option key={item.id} value={item.id}>{item.label}</option>)}
        </select>
      </Field>
      <Field label={t('subscriptionName')}>
        <input data-testid="platform-login-name" value={name} onChange={event => setName(event.target.value)} placeholder={t('subscriptionNamePlaceholder')} required maxLength={120} disabled={Boolean(start)} />
      </Field>
    </div>
    <div className="actions">
      <button data-testid="platform-login-start" className="button button-primary" disabled={!name.trim() || begin.isPending || Boolean(start)} onClick={() => begin.mutate()}>
        <ExternalLink size={16} />{t(begin.isPending ? 'working' : 'platformLoginStart')}
      </button>
      {start && <button className="button" data-testid="platform-login-cancel" disabled={cancel.isPending} onClick={() => cancel.mutate()}>{t('cancel')}</button>}
    </div>
    {begin.error && <ErrorNotice error={begin.error} />}
    {done && <SuccessNotice>{t('platformLoginDone')}</SuccessNotice>}
    {start && <div className="notice notice-stack" role="status" data-testid="platform-login-instructions">
      <p className="break-any"><a className="mono" href={start.authorize_url} target="_blank" rel="noreferrer noopener">{start.authorize_url}</a></p>
      {start.detail?.user_code && <>
        <p>{t('platformLoginCodeHint')}</p>
        <p className="mono" data-testid="platform-login-code">{start.detail.user_code}</p>
      </>}
      {start.instruction && <p className="hint">{start.instruction}</p>}
      <p className="hint">{t(polling ? 'platformLoginWaiting' : 'platformLoginOpenLink')}</p>
      {warning && <p className="hint" data-testid="platform-login-warning">{warning}</p>}
    </div>}
  </section>;
}
