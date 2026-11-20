import { useMutation } from '@tanstack/react-query';
import { useEffect, useRef, useState } from 'react';
import { FlaskConical, Network, Pencil, PlugZap, Power, RefreshCw, Trash2 } from 'lucide-react';
import type { ProviderGroup, Source, SourceTest } from '../../lib/types';
import { api, sourceInput } from '../../lib/api';
import { refreshRequests, refreshSources, refreshVerification, usePlugins, useVerification } from '../../lib/queries';
import { validVerificationSelection } from '../../lib/verification';
import { formatDate, sanitize } from '../../lib/format';
import type { MessageKey } from '../../i18n';
import { describeErrorCode } from '../../i18n/errors';
import { Badge, ErrorNotice, StatusBadge, SuccessNotice } from '../../components/UI';
import { ModelSelection, ModelVerification, verificationLabels } from '../../components/Verification';
import { usePreferences } from '../../components/Preferences';

type Action = 'sync' | 'test' | 'probe' | 'toggle' | 'delete' | 'verify' | 'stop';
const probeAuthLabels = { ok: 'probeAuthOk', rejected: 'probeAuthRejected', unproven: 'probeAuthUnproven' } as const;
const probeModelsLabels = { ok: 'probeModelsOk', missing: 'probeModelsMissing', error: 'probeModelsError', untested: 'probeModelsUntested' } as const;
export interface SourceCardProps {
  source: Source;
  onEdit: () => void;
  /**
   * Where the source's credential comes from, from the catalogue.
   *
   * `undefined` when the source has no `provider_id`: a hand-typed endpoint's
   * group is genuinely unknown, and guessing it from the address would be wrong in
   * the cases that matter (a charity relay at a plausible-looking domain).
   */
  providerGroup?: ProviderGroup;
}
export function SourceCard({ source, onEdit, providerGroup }: SourceCardProps) {
  const { t, language } = usePreferences();
  const verification = useVerification(source.id);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const [selectedModel, setSelectedModel] = useState('');
  const [selectedModels, setSelectedModels] = useState<string[]>([]);
  const [notice, setNotice] = useState<MessageKey | null>(null);
  const [probe, setProbe] = useState<SourceTest | null>(null);
  const [endpoint, setEndpoint] = useState<import('../../lib/types').EndpointProbe | null>(null);
  const model = source.models.includes(selectedModel) ? selectedModel : source.models[0] ?? '';
  const active = verification.data?.batches.filter(batch => batch.queued > 0 || batch.running > 0) ?? [];
  // A source whose adapter is no longer registered cannot serve requests. Say so
  // on the card: the request would fail with 503, so silence here is misleading.
  const plugins = usePlugins();
  const registered = plugins.data?.plugins;
  // Judge availability only against a catalog that actually loaded. An absent or
  // unexpected payload must not flag every card, nor crash the page.
  const pluginMissing = Array.isArray(registered) && !registered.some(plugin => plugin.id === source.plugin_id);
  const mutation = useMutation({
    mutationFn: async (action: Action) => {
      setNotice(null); setProbe(null); setEndpoint(null);
      if (action === 'probe') setEndpoint(await api.probeSource(source.id));
      else if (action === 'test') setProbe(await api.testSource(source.id, model));
      else if (action === 'verify') {
        if (!source.enabled || !validVerificationSelection(selectedModels, source.models)) return;
        await api.verifyModels(source.id, selectedModels);
      } else if (action === 'stop') await api.stopVerification(source.id);
      else if (action === 'sync') { await api.syncSource(source.id); setNotice('syncDone'); }
      else if (action === 'toggle') { await api.saveSource(sourceInput(source, !source.enabled, verification.data?.settings), source.id); setNotice('sourceToggled'); }
      else await api.deleteSource(source.id);
    },
    onSettled: () => {
      if (!mounted.current) return;
      void refreshSources(); void refreshRequests(); void refreshVerification(source.id);
      // A detached observer must not recreate a protected query after logout.
      if (mounted.current) void verification.refetch();
    },
  });
  function act(action: Action) {
    const confirmation = action === 'delete' ? t('deleteSourceConfirm', { name: source.name })
      : action === 'sync' ? t(source.is_demo ? 'demoSyncConfirm' : 'syncConfirm', { name: source.name })
        : action === 'test' ? t(source.is_demo ? 'demoTestConfirm' : 'testConfirm', { name: source.name, model })
          : action === 'verify' ? t(source.is_demo ? 'demoTestConfirm' : 'verificationConfirm', { name: source.name, count: selectedModels.length }) : '';
    if (!confirmation || window.confirm(confirmation)) mutation.mutate(action);
  }
  return <article className="panel source-card" data-testid={`source-${source.id}`}>
    <div className="source-card-header"><span className="source-icon"><Network size={19} /></span><div className="source-identity"><h2>{source.name}</h2><code>{sanitize(source.base_url)}</code></div>
      <div className="badges">
        {/* A charity relay's key is not issued by the vendor, so its availability
            is nobody's promise. Stated on the card because that is where the
            operator looks when a source dies — a note in the add drawer's category
            hint is read once, months before it matters. */}
        {providerGroup === 'charity' && <Badge tone="warning">{t('charityBadge')}</Badge>}
        <Badge tone={source.is_demo ? 'warning' : 'accent'}>{t(source.is_demo ? 'demo' : 'live')}</Badge>
        {/* A demo source's status *is* "demo", so rendering it beside the type
            badge printed 演示 twice. The type badge already carries it. */}
        {!source.is_demo && <StatusBadge status={source.enabled ? source.status : 'disabled'} />}</div>
    </div>
    {source.is_demo && <p className="hint">{t('demoNotice')}</p>}
    <div className="source-meta"><span>{t('plugin')}: <code data-testid={`source-plugin-${source.id}`}>{sanitize(source.plugin_id)}</code></span><span>{source.auth_kind === 'bearer' ? t('bearer') : t('noAuth')}</span><span>{t(source.has_secret ? 'secretStored' : 'secretAbsent')}</span><span>{t('updated')} {formatDate(source.updated_at, language, t('unknown'))}</span></div>
    {pluginMissing && <p className="notice notice-error" role="status" data-testid={`source-plugin-missing-${source.id}`}>{t('pluginUnavailableSource')}</p>}
    {/* Each model is a row, not a chip. A chip sized to its content made one
        entry 289px and the next 61px inside a wrapping flex box, so a 3-model
        list scrolled inside a 140px window and the two-line request-id text sat
        beside a one-line label. A row gives every model the same full width and
        lets the card grow to fit, which is what the operator came to read. */}
    <div className="model-list" aria-label={t('models')}>{source.models.length ? source.models.map(model => <div className="model-row" key={model}><code>{model}</code><ModelVerification state={verification.data} model={model} demo={source.is_demo} /></div>) : <p className="hint">{t('noModels')}</p>}</div>
    {source.last_error && <p className="notice notice-error">{describeErrorCode(source.last_error, language) ?? sanitize(source.last_error)}</p>}
    <div className="source-actions"><div className="actions">
      {!source.is_demo && <><button className="button button-small" onClick={onEdit} disabled={mutation.isPending}><Pencil size={14} />{t('edit')}</button><button className="button button-small" onClick={() => act('toggle')} disabled={mutation.isPending}><Power size={14} />{t(source.enabled ? 'disable' : 'enable')}</button></>}
      <button className="button button-small" onClick={() => act('sync')} disabled={mutation.isPending || !source.enabled}><RefreshCw size={14} />{t('sync')}</button>
      <button className="button button-small" data-testid={`source-probe-${source.id}`} onClick={() => act('probe')} disabled={mutation.isPending || !source.enabled}><PlugZap size={14} />{t('probeEndpoint')}</button>
      <button className="icon-button button-danger" onClick={() => act('delete')} disabled={mutation.isPending} aria-label={`${t('delete')} ${source.name}`}><Trash2 size={16} /></button>
    </div></div>
    <div className="source-test"><select aria-label={`${t('testModel')} · ${source.name}`} value={model} onChange={event => setSelectedModel(event.target.value)} disabled={!source.models.length || mutation.isPending}>{!model && <option value="">{t('noModels')}</option>}{source.models.map(model => <option key={model} value={model}>{model}</option>)}</select>
      <button className="button button-small" onClick={() => act('test')} disabled={!model || !source.enabled || mutation.isPending}><FlaskConical size={14} />{t('test')}</button></div>
    <details><summary>{t('verificationTitle')}</summary><div className="stack">
      <p className="notice notice-warning">{t(source.is_demo ? 'demoNotice' : 'verificationCost')}</p>
      <ModelSelection models={source.models} selected={selectedModels} onChange={setSelectedModels} disabled={!source.enabled || mutation.isPending} />
      <button className="button button-small" onClick={() => act('verify')} disabled={!source.enabled || mutation.isPending || !validVerificationSelection(selectedModels, source.models)}>{t('verificationManual')}</button>
      {verification.data && <p className="hint">{t('verificationDaily', { count: verification.data.automatic_attempts_today, limit: verification.data.daily_limit })}</p>}
    </div></details>
    {active.map(batch => <div key={batch.id} role="status" className="notice"><span>{t('verificationProgress', { completed: batch.completed, total: batch.total, queued: batch.queued, running: batch.running, cancelled: batch.cancelled })}</span></div>)}
    {active.length > 0 && <button className="button button-small" onClick={() => act('stop')} disabled={mutation.isPending}>{t('verificationStop')}</button>}
    {verification.error && <ErrorNotice error={verification.error} retry={() => { void verification.refetch(); }} />}
    {mutation.isPending && <p role="status" className="hint">{t('working')}</p>}{mutation.error && <ErrorNotice error={mutation.error} />}
    {notice && <SuccessNotice>{t(notice)}</SuccessNotice>}
    {probe && <div role="status" className="notice">{t(source.is_demo ? 'demoTestDone' : 'verificationTestDone', { status: t(verificationLabels[probe.status === 'verified' ? 'available' : probe.status]) })}<span className="block mono">{probe.model || model} · {t('requestId')}: {sanitize(probe.request_id)}</span>{probe.applied === false && <p>{t('verificationNotApplied')}</p>}</div>}
    {endpoint && <div role="status" data-testid={`endpoint-result-${source.id}`} className={endpoint.reachable && endpoint.auth === 'ok' && endpoint.models_endpoint === 'ok' ? 'notice' : 'notice notice-error'}>
      <span>{(endpoint.reachable && endpoint.auth === 'ok' && endpoint.models_endpoint === 'ok')
        ? t('probeReportReachable', {
            auth: t(probeAuthLabels[endpoint.auth]),
            models: t(probeModelsLabels[endpoint.models_endpoint]),
            count: endpoint.model_count, ms: endpoint.duration_ms,
          })
        : t('probeReportFailed', {
            auth: t(probeAuthLabels[endpoint.auth]),
            models: t(probeModelsLabels[endpoint.models_endpoint]),
            code: describeErrorCode(endpoint.error_code ?? '', language) ?? sanitize(endpoint.error_code ?? ''),
          })}</span>
      {endpoint.status_applied === false && <p>{t('probeStatusNotApplied')}</p>}
    </div>}
  </article>;
}
