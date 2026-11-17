import { useMutation } from '@tanstack/react-query';
import { useState, type FormEvent } from 'react';
import { api } from '../../lib/api';
import { refreshSources, refreshVerification, usePlugins, useVerification } from '../../lib/queries';
import { ModelSelection } from '../../components/Verification';
import { parseModels, validVerificationSelection } from '../../lib/verification';
import type { VerificationSettings } from '../../lib/types';
import type { AuthKind, Source, SourceInput } from '../../lib/types';
import type { MessageKey } from '../../i18n';
import { usePreferences } from '../../components/Preferences';
import { Modal } from '../../components/Modal';
import { ErrorNotice, Field } from '../../components/UI';
import { PluginFields } from '../../components/PluginFields';
import { fieldBinding, pluginFields, pluginRunnable, pluginSchemaSupported, pluginText, validatePluginFields } from '../../lib/pluginFields';
import { sanitize } from '../../lib/format';

export interface SourceFormProps { source?: Source; onClose: () => void; onSaved: () => void }
export function SourceForm({ source, onClose, onSaved }: SourceFormProps) {
  const { t, language } = usePreferences();
  const plugins = usePlugins();
  const [name, setName] = useState(source?.name ?? '');
  const [url, setUrl] = useState(source?.base_url ?? '');
  const [auth, setAuth] = useState<AuthKind>(source?.auth_kind ?? 'bearer');
  const [pluginId, setPluginId] = useState(source?.plugin_id ?? '');
  const [secret, setSecret] = useState('');
  const [models, setModels] = useState(source?.models.join('\n') ?? '');
  const [enabled, setEnabled] = useState(source?.enabled ?? true);
  const [allowPrivate, setAllowPrivate] = useState(source?.allow_private ?? false);
  const [clearSecret, setClearSecret] = useState(false);
  const verificationQuery = useVerification(source?.id, false);
  const [verificationEdit, setVerificationEdit] = useState<VerificationSettings | null>(null);
  const settings = verificationEdit ?? verificationQuery.data?.settings ?? { enabled: false, models: [] };
  const modelList = parseModels(models);
  const verification = { ...settings, models: [...new Set(settings.models)].filter(model => modelList.includes(model)) };
  const availablePlugins = plugins.data?.plugins ?? [];
  const selectablePlugins = availablePlugins.filter(pluginRunnable);
  const builtInPlugin = selectablePlugins.find(plugin => plugin.built_in)?.id;
  const selectedPlugin = pluginId || source?.plugin_id || builtInPlugin || '';
  const descriptor = availablePlugins.find(plugin => plugin.id === selectedPlugin);
  const fields = pluginFields(descriptor, t);
  const schemaUnsupported = !pluginSchemaSupported(descriptor, fields);
  const catalogReady = !plugins.isPending && !plugins.error && Boolean(plugins.data);
  const safePlugin = catalogReady && Boolean(descriptor && pluginRunnable(descriptor)) && !schemaUnsupported;
  const [pluginChanged, setPluginChanged] = useState(false);
  const retainSecret = Boolean(source?.has_secret && !clearSecret && !pluginChanged);
  const values = { base_url: url, secret, allow_private: allowPrivate };
  const placement = descriptor?.protocol_profile?.auth_placement ?? 'bearer';
  // A built-in adapter places the credential itself, so `auth_placement = none`
  // means "the host must not add a header", not "this source needs no
  // credential". Switch the selector to "no auth" only when the schema really
  // declares no required secret; otherwise the form would demand a key it had
  // just disabled.
  const adapterOwnsCredential = descriptor?.adapter_kind === 'builtin'
    && (descriptor?.auth_schema?.fields ?? []).some(field => fieldBinding(field) === 'secret' && field.required);
  const authHint = placement === 'header' ? t('pluginHeaderAuth', { header: sanitize(descriptor?.protocol_profile?.auth_header ?? '') })
    : t(placement === 'none' && !adapterOwnsCredential ? 'pluginNoAuth' : 'pluginBearerAuth');
  function changePlugin(id: string) {
    setPluginId(id); setSecret(''); setPluginChanged(true); setClearSecret(Boolean(source?.has_secret));
    const next = availablePlugins.find(plugin => plugin.id === id);
    const nextFields = next?.auth_schema?.fields ?? [];
    const nextNeedsSecret = nextFields.some(field => fieldBinding(field) === 'secret' && field.required);
    const nextOwns = next?.adapter_kind === 'builtin' && nextNeedsSecret;
    if (next?.protocol_profile) setAuth(next.protocol_profile.auth_placement === 'none' && !nextOwns ? 'none' : 'bearer');
  }
  const [validation, setValidation] = useState<MessageKey | null>(null);
  const mutation = useMutation({
    mutationFn: (input: SourceInput) => api.saveSource(input, source?.id),
    onSuccess: saved => { setSecret(''); void refreshSources(); void refreshVerification(saved.id); onSaved(); },
  });
  function submit(event: FormEvent) {
    event.preventDefault();
    if (mutation.isPending) return;
    setValidation(null);
    if (!safePlugin) { setValidation(schemaUnsupported ? 'pluginUnsupportedFields' : 'pluginNotAvailable'); return; }
    if (!name.trim()) { setValidation('pluginRequiredFields'); return; }
    const fieldError = validatePluginFields(fields, values, auth, retainSecret);
    if (fieldError) { setValidation(fieldError); return; }
    // "none" placement only means the host adds no header; an adapter that sends
    // the credential itself still needs it, so the selector must stay on bearer
    // for those and the no-auth rule applies only to credential-free profiles.
    if (placement === 'none' && !adapterOwnsCredential && auth !== 'none') { setValidation('pluginNoAuth'); return; }
    const modelList = parseModels(models);
    if (modelList.some(model => model.includes('@'))) { setValidation('invalidModel'); return; }
    if (verification.enabled && (source?.is_demo || !validVerificationSelection(verification.models, modelList))) { setValidation('verificationInvalid'); return; }
    const savedVerification = { enabled: !source?.is_demo && verification.enabled, models: verification.models.filter(model => modelList.includes(model)).slice(0, 20) };
    mutation.mutate({ name: name.trim(), base_url: url.trim(), auth_kind: auth, plugin_id: selectedPlugin, enabled, allow_private: allowPrivate,
      models: modelList, secret: secret.trim() || undefined, clear_secret: clearSecret,
      ...(!source || verificationEdit || verificationQuery.data ? { verification: savedVerification } : {}) });
  }
  return <Modal title={t(source ? 'editSource' : 'addSource')} onClose={onClose} busy={mutation.isPending} wide>
    <form className="modal-body stack" data-testid="source-form" onSubmit={submit}>
      <fieldset disabled={mutation.isPending} className="form-grid">
        <Field label={t('sourceName')}><input data-testid="source-name" autoFocus value={name} onChange={event => setName(event.target.value)} placeholder={t('namePlaceholder')} required maxLength={120} /></Field>
        <Field label={t('authKind')} hint={authHint}><select aria-label={t('authKind')} value={auth} onChange={event => setAuth(event.target.value as AuthKind)}><option value="bearer">{t('bearer')}</option><option value="none">{t('noAuth')}</option></select></Field>
        <div className="span-all"><Field label={t('plugin')} hint={t('pluginHint')}>
          <select data-testid="source-plugin" value={selectedPlugin} onChange={event => changePlugin(event.target.value)} disabled={!catalogReady || !selectablePlugins.length}>
            {!selectablePlugins.some(plugin => plugin.id === selectedPlugin) && <option disabled value={selectedPlugin}>{selectedPlugin ? t('pluginCurrentUnavailable', { id: sanitize(selectedPlugin) }) : t('pluginChoose')}</option>}
            {selectablePlugins.map(plugin => <option key={plugin.id} value={plugin.id}>{pluginText(plugin.name_i18n, language, plugin.name)} · {sanitize(plugin.id)}</option>)}
          </select>
        </Field>
          {source && source.plugin_id !== selectedPlugin && <p className="hint">{t('pluginChangeResetsVerification')}</p>}
          {pluginChanged && <p className="hint">{t('pluginFreshSecret')}</p>}
          {plugins.error && <><ErrorNotice error={plugins.error} retry={() => { void plugins.refetch(); }} /><p className="hint">{t('pluginListUnavailable')}</p></>}
          {schemaUnsupported && <p role="alert" className="notice notice-error">{t('pluginUnsupportedFields')}</p>}
          {descriptor?.unavailable_reason && <p className="notice notice-warning">{sanitize(descriptor.unavailable_reason)}</p>}
        </div>
        <PluginFields fields={fields} values={values} auth={auth} hasStoredSecret={retainSecret} pluginId={selectedPlugin} plugin={descriptor} onChange={(binding, value) => {
          if (binding === 'base_url') setUrl(String(value));
          else if (binding === 'allow_private') setAllowPrivate(Boolean(value));
          else { setSecret(String(value)); if (value) setClearSecret(false); }
        }} />
        {source?.has_secret && <label className="check-label span-all"><input type="checkbox" checked={clearSecret} disabled={pluginChanged} onChange={event => { setClearSecret(event.target.checked); if (event.target.checked) setSecret(''); }} />{t('clearSecret')}</label>}
        <div className="span-all"><Field label={t('manualModels')} hint={t('modelsHint')}><textarea data-testid="source-models" rows={3} value={models} onChange={event => setModels(event.target.value)} placeholder="gpt-4o-mini" spellCheck={false} /></Field></div>
        <div className="span-all stack"><h3>{t('verificationTitle')}</h3><p className="hint">{t('verificationCost')}</p>
          {verificationQuery.error && <ErrorNotice error={verificationQuery.error} />}
          <label className="check-label"><input type="checkbox" checked={verification.enabled && !source?.is_demo} disabled={Boolean(source?.is_demo || (source && !verificationQuery.data))} onChange={event => setVerificationEdit({ ...verification, enabled: event.target.checked })} />{t('verificationAutomatic')}</label>
          <ModelSelection models={modelList} selected={verification.models} disabled={Boolean(source?.is_demo || (source && !verificationQuery.data))} onChange={models => setVerificationEdit({ ...verification, models })} />
        </div>
        <label className="check-label span-all"><input type="checkbox" checked={enabled} onChange={event => setEnabled(event.target.checked)} />{t('sourceEnabled')}</label>
      </fieldset>
      {validation && <p role="alert" className="notice notice-error">{t(validation)}</p>}{mutation.error && <ErrorNotice error={mutation.error} />}
      <div className="actions form-actions"><button type="button" className="button" onClick={onClose} disabled={mutation.isPending}>{t('cancel')}</button><button data-testid="source-save" className="button button-primary" disabled={mutation.isPending || !name.trim() || !safePlugin}>{t(mutation.isPending ? 'saving' : source ? 'save' : 'addSource')}</button></div>
    </form>
  </Modal>;
}
