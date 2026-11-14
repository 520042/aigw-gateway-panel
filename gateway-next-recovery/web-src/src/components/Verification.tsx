import { usePreferences } from './Preferences';
import { Badge } from './UI';
import { formatDate, sanitize } from '../lib/format';
import { modelCheck, modelStatus, MAX_VERIFICATION_MODELS } from '../lib/verification';
import type { VerificationState } from '../lib/types';
import type { MessageKey } from '../i18n';
export const verificationLabels: Record<ReturnType<typeof modelStatus>, MessageKey> = { available: 'verificationAvailable', unavailable: 'verificationUnavailable', inconclusive: 'verificationInconclusive', stale: 'verificationStale', unverified: 'statusUnverified' };
export function ModelSelection({ models, selected, onChange, disabled = false }: { models: string[]; selected: string[]; onChange: (models: string[]) => void; disabled?: boolean }) {
  const { t } = usePreferences();
  const available = [...new Set(models)];
  const selection = [...new Set(selected)].filter(model => available.includes(model));
  return <fieldset className="stack" disabled={disabled}><legend>{t('verificationSelection', { count: selection.length })}</legend>
    {available.length > 0 && available.length <= MAX_VERIFICATION_MODELS && <button type="button" className="button button-small" onClick={() => onChange([...available])}>{t('verificationSelectAll')}</button>}
    {available.map(model => <label className="check-label" key={model}><input type="checkbox" checked={selection.includes(model)} disabled={!selection.includes(model) && selection.length >= MAX_VERIFICATION_MODELS} onChange={event => onChange(event.target.checked ? [...selection, model] : selection.filter(item => item !== model))} />{model}</label>)}
    {!available.length && <p className="hint">{t('noModels')}</p>}
  </fieldset>;
}
export function ModelVerification({ state, model, demo = false }: { state?: VerificationState; model: string; demo?: boolean }) {
  const { t, language } = usePreferences();
  const status = modelStatus(state, model); const check = modelCheck(state, model);
  return <div className="stack"><div className="badges"><Badge tone={status === 'available' ? 'good' : status === 'unavailable' ? 'bad' : 'neutral'}>{t(verificationLabels[status])}</Badge>{demo && <Badge tone="warning">{t('verificationSimulated')}</Badge>}</div>
    {check && <div className="hint"><span>{t('verificationLastChecked')}: {formatDate(check.checked_at, language, t('unknown'))}</span><span className="block">{t('duration')}: {check.duration_ms} ms</span>{check.error_code && <span className="block">{t('errorCode')}: <code>{sanitize(check.error_code)}</code></span>}{check.request_id && <span className="block">{t('requestId')}: <code>{sanitize(check.request_id)}</code></span>}</div>}
  </div>;
}
