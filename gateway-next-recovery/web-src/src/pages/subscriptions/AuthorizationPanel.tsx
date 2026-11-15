import { useCallback, useEffect, useRef, useState } from 'react';
import { useMutation } from '@tanstack/react-query';
import { ExternalLink, KeyRound, Smartphone } from 'lucide-react';
import { api } from '../../lib/api';
import { queryClient, queryKeys } from '../../lib/queries';
import { usePreferences } from '../../components/Preferences';
import { usePageVisible } from '../../components/PageVisibility';
import { ErrorNotice, Field, SuccessNotice } from '../../components/UI';
import type { DeviceStart, PkceStart, PresetStart } from '../../lib/types';

type Flow = 'preset' | 'pkce' | 'device';

/** Standard authorization flows. Endpoints are always operator-supplied:
 * no platform is assumed, and the gateway never discovers them. */
export function AuthorizationPanel() {
  const { t } = usePreferences();
  const [flow, setFlow] = useState<Flow>('pkce');
  const [name, setName] = useState('');
  const [authorizeEndpoint, setAuthorizeEndpoint] = useState('');
  const [deviceEndpoint, setDeviceEndpoint] = useState('');
  const [tokenEndpoint, setTokenEndpoint] = useState('');
  const [clientId, setClientId] = useState('');
  const [clientSecret, setClientSecret] = useState('');
  const [scope, setScope] = useState('');
  const [allowPrivate, setAllowPrivate] = useState(false);
  const [preset, setPreset] = useState<PresetStart | null>(null);
  const [presetCode, setPresetCode] = useState('');
  const [presetDone, setPresetDone] = useState(false);
  const [pkce, setPkce] = useState<PkceStart | null>(null);
  const [device, setDevice] = useState<DeviceStart | null>(null);
  const [polling, setPolling] = useState(false);
  const pollTimer = useRef<number | null>(null);
  // Bumped whenever the flow restarts or the panel is left, so a request that
  // was already in flight cannot schedule another tick for a stale attempt.
  const pollGeneration = useRef(0);
  const visible = usePageVisible();

  const stopPolling = useCallback(() => {
    pollGeneration.current += 1;
    if (pollTimer.current !== null) {
      window.clearTimeout(pollTimer.current);
      pollTimer.current = null;
    }
    setPolling(false);
  }, []);

  useEffect(() => () => stopPolling(), [stopPolling]);

  const redirectUri = (() => {
    if (typeof window === 'undefined') return '';
    return `${window.location.origin}/api/v1/subscriptions/oauth/callback`;
  })();

  const startPreset = useMutation({
    mutationFn: async () => api.startPresetAuthorization({ platform: 'claude_code', name: name.trim() }),
    onSuccess: result => { setPreset(result); setPresetCode(''); setPresetDone(false); },
  });
  const completePreset = useMutation({
    mutationFn: async () => api.completePresetAuthorization({ authorization_id: preset!.authorization_id, code: presetCode.trim() }),
    onSuccess: () => {
      setPresetDone(true);
      setPreset(null);
      setPresetCode('');
      void queryClient.invalidateQueries({ queryKey: queryKeys.subscriptions });
    },
  });
  const startPkce = useMutation({
    mutationFn: async () => api.startPkceAuthorization({
      name: name.trim(), authorize_endpoint: authorizeEndpoint.trim(),
      token_endpoint: tokenEndpoint.trim(), client_id: clientId.trim(),
      ...(clientSecret.trim() ? { client_secret: clientSecret.trim() } : {}),
      ...(scope.trim() ? { scope: scope.trim() } : {}),
      redirect_uri: redirectUri, allow_private: allowPrivate,
    }),
    onSuccess: result => setPkce(result),
  });
  const startDevice = useMutation({
    mutationFn: async () => api.startDeviceAuthorization({
      name: name.trim(), device_authorization_endpoint: deviceEndpoint.trim(),
      token_endpoint: tokenEndpoint.trim(), client_id: clientId.trim(),
      ...(clientSecret.trim() ? { client_secret: clientSecret.trim() } : {}),
      ...(scope.trim() ? { scope: scope.trim() } : {}),
      allow_private: allowPrivate,
    }),
    onSuccess: result => {
      setDevice(result);
      stopPolling();
      schedulePoll(result, Math.max(1, result.interval_seconds));
    },
  });

  /** Poll one tick, honouring the server's interval and the attempt identity. */
  function schedulePoll(auth: DeviceStart, delaySeconds: number) {
    const generation = pollGeneration.current;
    setPolling(true);
    const tick = async () => {
      if (generation !== pollGeneration.current) return;
      try {
        const result = await api.pollDeviceAuthorization(auth.authorization_id);
        if (generation !== pollGeneration.current) return;
        if (result.status === 'authorized') {
          stopPolling();
          setDevice(null);
          void queryClient.invalidateQueries({ queryKey: queryKeys.subscriptions });
          return;
        }
        // The provider may ask for a longer interval (slow_down).
        const next = Math.max(1, result.interval_seconds ?? auth.interval_seconds);
        pollTimer.current = window.setTimeout(tick, next * 1000);
      } catch {
        // Refused, expired or unreachable: stop instead of hammering, and let
        // the account list stay authoritative.
        if (generation !== pollGeneration.current) return;
        stopPolling();
        setDevice(null);
        void queryClient.invalidateQueries({ queryKey: queryKeys.subscriptions });
      }
    };
    pollTimer.current = window.setTimeout(tick, delaySeconds * 1000);
  }

  // Leaving the page (the console keeps pages mounted) pauses polling; coming
  // back resumes it without restarting the provider-side attempt.
  useEffect(() => {
    if (!visible) {
      if (pollTimer.current !== null) {
        window.clearTimeout(pollTimer.current);
        pollTimer.current = null;
      }
      setPolling(false);
      return;
    }
    if (device && !pollTimer.current) {
      schedulePoll(device, Math.max(1, device.interval_seconds));
    }
    // schedulePoll is stable for one attempt; re-running on `device`/`visible`
    // only is the intent here.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [visible, device]);

  function refreshAccounts() {
    void queryClient.invalidateQueries({ queryKey: queryKeys.subscriptions });
  }

  const busy = startPkce.isPending || startDevice.isPending;
  const canSubmit = flow === 'preset'
    ? Boolean(name.trim() && !busy)
    : Boolean(name.trim() && tokenEndpoint.trim() && clientId.trim()
      && (flow === 'pkce' ? authorizeEndpoint.trim() : deviceEndpoint.trim()) && !busy);

  return <section className="panel" data-testid="authorization-panel">
    <h2><KeyRound size={18} />{t('authorizationTitle')}</h2>
    <p className="hint">{t('authorizationHint')}</p>
    <div className="filter-bar">
      <select data-testid="authorization-flow" value={flow} onChange={event => { stopPolling(); setFlow(event.target.value as Flow); setPkce(null); setDevice(null); }} disabled={busy}>
        <option value="preset">{t('authorizationFlowPreset')}</option>
        <option value="pkce">{t('authorizationFlowPkce')}</option>
        <option value="device">{t('authorizationFlowDevice')}</option>
      </select>
    </div>
    <div className="runtime-grid">
      <Field label={t('subscriptionName')}>
        <input data-testid="authorization-name" value={name} onChange={event => setName(event.target.value)} placeholder={t('subscriptionNamePlaceholder')} required maxLength={120} disabled={busy} />
      </Field>
      {flow !== 'preset' && <Field label={t('subscriptionClientId')}>
        <input data-testid="authorization-client-id" value={clientId} onChange={event => setClientId(event.target.value)} required maxLength={256} disabled={busy} />
      </Field>}
    </div>
    {flow === 'preset' ? <p className="hint" data-testid="preset-hint">{t('authorizationPresetHint')}</p> : <>
    {flow === 'pkce' ? <Field label={t('authorizationEndpoint')} hint={t('authorizationEndpointHint')}>
      <input data-testid="authorization-endpoint" type="url" value={authorizeEndpoint} onChange={event => setAuthorizeEndpoint(event.target.value)} placeholder="https://provider.example/authorize" required disabled={busy} />
    </Field> : <Field label={t('deviceEndpoint')} hint={t('deviceEndpointHint')}>
      <input data-testid="device-endpoint" type="url" value={deviceEndpoint} onChange={event => setDeviceEndpoint(event.target.value)} placeholder="https://provider.example/device/authorize" required disabled={busy} />
    </Field>}
    <div className="runtime-grid">
      <Field label={t('authorizationTokenEndpoint')} hint={t('authorizationTokenEndpointHint')}>
        <input data-testid="authorization-token-endpoint" type="url" value={tokenEndpoint} onChange={event => setTokenEndpoint(event.target.value)} placeholder="https://provider.example/token" required disabled={busy} />
      </Field>
      <Field label={t('authorizationScope')}>
        <input data-testid="authorization-scope" value={scope} onChange={event => setScope(event.target.value)} placeholder={t('authorizationScopePlaceholder')} maxLength={512} disabled={busy} />
      </Field>
    </div>
    <Field label={t('subscriptionClientSecret')} hint={t('subscriptionSecretHint')}>
      <input data-testid="authorization-client-secret" type="password" value={clientSecret} onChange={event => setClientSecret(event.target.value)} autoComplete="new-password" disabled={busy} />
    </Field>
    <label className="check-label"><input data-testid="authorization-allow-private" type="checkbox" checked={allowPrivate} onChange={event => setAllowPrivate(event.target.checked)} />{t('subscriptionAllowPrivate')}</label>
    {flow === 'pkce' && <p className="hint mono">{t('authorizationRedirect', { uri: redirectUri })}</p>}
    </>}
    <div className="actions">
      <button data-testid="authorization-start" className="button button-primary" disabled={!canSubmit} onClick={() => {
        stopPolling(); setPkce(null); setDevice(null); setPresetDone(false);
        if (flow === 'preset') startPreset.mutate();
        else if (flow === 'pkce') startPkce.mutate();
        else startDevice.mutate();
      }}>
        {flow === 'device' ? <Smartphone size={16} /> : <ExternalLink size={16} />}
        {t(busy ? 'working' : flow === 'preset' ? 'authorizationStartPreset' : flow === 'pkce' ? 'authorizationStartPkce' : 'authorizationStartDevice')}
      </button>
    </div>
    {startPreset.error && <ErrorNotice error={startPreset.error} />}
    {completePreset.error && <ErrorNotice error={completePreset.error} />}
    {presetDone && <SuccessNotice>{t('authorizationPresetDone')}</SuccessNotice>}
    {preset && <div className="notice notice-stack" role="status" data-testid="preset-instructions">
      <p>{t('authorizationPresetStep1')}</p>
      <p className="break-any"><a className="mono" href={preset.authorization_url} target="_blank" rel="noreferrer noopener">{preset.authorization_url}</a></p>
      <p>{t('authorizationPresetStep2')}</p>
      <Field label={t('authorizationPresetCode')}>
        <input data-testid="preset-code" value={presetCode} onChange={event => setPresetCode(event.target.value)} placeholder={t('authorizationPresetCodePlaceholder')} maxLength={8192} autoComplete="off" spellCheck={false} />
      </Field>
      <button data-testid="preset-complete" className="button button-small" disabled={!presetCode.trim() || completePreset.isPending} onClick={() => completePreset.mutate()}>
        {t(completePreset.isPending ? 'working' : 'authorizationPresetFinish')}
      </button>
    </div>}
    {startPkce.error && <ErrorNotice error={startPkce.error} />}
    {startDevice.error && <ErrorNotice error={startDevice.error} />}
    {pkce && <div className="notice" role="status" data-testid="pkce-instructions">
      <p>{t('authorizationOpenUrl')}</p>
      <p><a className="mono" href={pkce.authorization_url} target="_blank" rel="noreferrer noopener">{pkce.authorization_url}</a></p>
      <p className="hint">{t('authorizationCallbackHint')}</p>
      <button className="button button-small" onClick={refreshAccounts}>{t('authorizationRefreshList')}</button>
    </div>}
    {device && <div className="notice" role="status" data-testid="device-instructions">
      <p>{t('authorizationDeviceCode')}: <strong className="mono">{device.user_code}</strong></p>
      <p><a className="mono" href={device.verification_uri} target="_blank" rel="noreferrer noopener">{device.verification_uri}</a></p>
      <p className="hint">{polling ? t('authorizationPolling') : t('authorizationPollStopped')}</p>
    </div>}
  </section>;
}
