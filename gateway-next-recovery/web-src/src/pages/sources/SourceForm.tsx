import { useMutation } from '@tanstack/react-query';
import { useEffect, useRef, useState, type FormEvent } from 'react';
import { api } from '../../lib/api';
import { refreshSources, refreshVerification, usePlugins, useProviders, useVerification } from '../../lib/queries';
import { ModelSelection } from '../../components/Verification';
import { parseModels, validVerificationSelection } from '../../lib/verification';
import type { VerificationSettings } from '../../lib/types';
import type { AdjustmentRule, LoginKind, Source, SourceInput } from '../../lib/types';
import type { MessageKey } from '../../i18n';
import { usePreferences } from '../../components/Preferences';
import { Drawer } from '../../components/Drawer';
import { ErrorNotice, Field } from '../../components/UI';
import { PluginFields } from '../../components/PluginFields';
import { AdjustmentEditor } from './AdjustmentEditor';
import {
  authKindFor, defaultBaseUrl, fieldBinding, fixedModels, pluginFields, pluginRunnable,
  pluginSchemaSupported, pluginText, validatePluginFields,
} from '../../lib/pluginFields';
import { sanitize } from '../../lib/format';

/**
 * How much of the form a source needs.
 *
 * - `full`       every field, for an edit or a hand-typed endpoint
 * - `keyless`    name / address / models only: the lane has no credential
 * - `credential` those plus the one secret field the plugin declares
 * - `driven`     those plus a login button; nothing to type until it succeeds
 */
type FormShape =
  /** Editing an existing source: every field, including the platform link. */
  | 'full'
  /** A hand-typed endpoint: adapter is a choice, the platform link is optional. */
  | 'manual'
  /** A keyless catalogue entry: no credential field at all. */
  | 'keyless'
  /** A catalogue entry whose credential the operator pastes. */
  | 'credential'
  /** A catalogue entry whose credential comes from a login flow. */
  | 'driven';

/** A catalogue entry to start from. Pre-fills the fields the platform already
 *  knows, so adding a source is "pick the platform, paste the credential". */
export interface SourcePreset {
  id: string; name: string; base_url: string; plugin_id: string; models?: string[];
  /**
   * How the platform's credential is obtained.
   *
   * The form uses this to decide which fields exist at all. A keyless lane has no
   * credential to type, so showing it an empty password box invites the operator
   * to invent one; a device-code platform has nothing to type until the login
   * finishes. One template for all three was the operator's objection, and it was
   * correct: the fields a platform needs are a property of that platform.
   */
  login?: LoginKind;
}
export interface SourceFormProps { source?: Source; preset?: SourcePreset; onClose: () => void; onSaved: () => void }
export function SourceForm({ source, preset, onClose, onSaved }: SourceFormProps) {
  const { t, language } = usePreferences();
  const plugins = usePlugins();
  const providers = useProviders();
  // A preset seeds the draft but never overrides an existing source: editing must
  // show what is stored, not what the catalogue suggests.
  const [name, setName] = useState(source?.name ?? preset?.name ?? '');
  const [url, setUrl] = useState(source?.base_url ?? preset?.base_url ?? '');
  const [pluginId, setPluginId] = useState(source?.plugin_id ?? preset?.plugin_id ?? '');
  // Which catalogue platform this source belongs to. Previously only a preset
  // could set it, so any hand-typed source was recorded as belonging to nothing
  // and the console's "linked" counter stayed at zero even with a full list. It
  // is an explicit, optional field: a source for an unlisted endpoint simply has
  // no platform, and that is different from "nobody said".
  const [providerId, setProviderId] = useState(source?.provider_id ?? preset?.id ?? '');
  /**
   * Which shape this form takes.
   *
   * Editing an existing source always uses the full form: it has a stored
   * credential and the operator may be correcting any field. Only a *new* source
   * from a catalogue entry narrows to what that platform actually needs.
   */
  // The platform's display name, resolved for the read-only summary a narrowed
  // form shows in place of the two selectors.
  const presetName = preset
    ? (providers.data?.providers.find(provider => provider.id === preset.id)?.name
      ?? { default: preset.name })
    : { default: '' };
  // `manual` exists so a hand-typed endpoint does not use a *different* form from
  // a catalogue platform. It did: choosing 自定义 opened the fully-featured form
  // with two extra dropdowns, which read as a separate window that happened to use
  // the same drawer. The only thing a hand-typed source genuinely needs beyond a
  // platform one is the adapter choice, because there is no platform to imply it.
  const shape: FormShape = source ? 'full'
    : !preset ? 'manual'
      : preset.login === 'none' ? 'keyless'
        : preset.login === 'device' || preset.login === 'oauth' ? 'driven'
          : 'credential';
  const [secret, setSecret] = useState('');
  /**
   * Result of asking the endpoint for its models.
   *
   * `idle` before the first attempt, `running` while it is in flight, `done` when
   * it succeeded, `failed` when it could not — a failure is not fatal: the email
   * style `catalogue` list stays and the operator can edit it.
   */
  const [modelFetch, setModelFetch] = useState<{ state: 'idle' | 'running' | 'done' | 'failed'; count: number; error?: string }>({ state: 'idle', count: 0 });
  // A preset carries the models the catalogue recorded for the platform. Ignoring
  // them left every source added from the catalogue with an empty model list, so
  // the operator had to retype nine model ids by hand and the verification panel
  // opened on "no models yet" for a platform whose models were already known.
  const [models, setModels] = useState(
    source?.models.join('\n') ?? preset?.models?.join('\n') ?? '',
  );
  const [enabled, setEnabled] = useState(source?.enabled ?? true);
  const [allowPrivate, setAllowPrivate] = useState(source?.allow_private ?? false);
  const [clearSecret, setClearSecret] = useState(false);
  // Read back rather than carried on `Source`: the rules are configuration the
  // operator edits, and folding them into every source response would send a rule
  // list nobody asked for.
  const [adjustments, setAdjustments] = useState<AdjustmentRule[] | null>(null);
  const verificationQuery = useVerification(source?.id, false);
  useEffect(() => {
    if (!source) return;
    let cancelled = false;
    void api.sourceAdjustments(source.id)
      .then(result => { if (!cancelled) setAdjustments(result.adjustments); })
      // A read failure leaves the editor empty rather than blocking the form: the
      // stored rules are still applied server-side, and refusing to edit a source
      // because a diagnostic read failed would be worse.
      .catch(() => { if (!cancelled) setAdjustments([]); });
    return () => { cancelled = true; };
  }, [source?.id]);
  const [verificationEdit, setVerificationEdit] = useState<VerificationSettings | null>(null);
  const settings = verificationEdit ?? verificationQuery.data?.settings ?? { enabled: false, models: [] };
  const modelList = parseModels(models);
  // Deliberately empty on a new source. Pre-selecting every model would mean each
  // add fires a real upstream call per model, which costs money and is exactly
  // what the "off by default" rule exists to prevent. The panel says "0 / 20"
  // beside a filled model list, so the hint below explains that the selection is
  // an opt-in rather than a sign the models were not applied.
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
  // Placement, auth kind and the fixed model list are all derived from the
  // manifest. A selector for any of them duplicated the schema and, for the two
  // profiles with an optional credential, actively disagreed with it.
  const auth = authKindFor(descriptor, fields, retainSecret ? 'stored' : secret);
  const placement = descriptor?.protocol_profile?.auth_placement ?? 'bearer';
  const lockedModels = fixedModels(descriptor);
  /**
   * What will actually be sent, not what the protocol is capable of.
   *
   * `authKindFor` returns `none` when the secret box is empty, so the old wording
   * ("this protocol does not send an upstream credential") appeared next to a
   * visible, fillable key field: the form said one thing and offered the opposite.
   * A profile with an *optional* secret is a keyless local endpoint until a key is
   * typed, so the hint now names the state.
   */
  const secretField = fields.find(field => fieldBinding(field) === 'secret');
  const secretOptional = Boolean(secretField) && !secretField?.required;
  const authHint = placement === 'header'
    ? t('pluginHeaderAuth', { header: sanitize(descriptor?.protocol_profile?.auth_header ?? '') })
    : !secretField
      ? t('pluginNoAuth')
      : auth === 'none'
        ? t(secretOptional ? 'pluginKeyOptionalUnset' : 'pluginNoAuth')
        : t('pluginBearerAuth');
  // A profile with a known vendor origin fills it in, so adding that source is
  // "pick the adapter, paste the key". The value stays editable: it is a
  // starting point, and the host still validates whatever is saved.
  const appliedDefault = useRef('');
  useEffect(() => {
    if (source) return;
    if (!descriptor || url) return;
    const known = defaultBaseUrl(descriptor);
    if (!known || appliedDefault.current === selectedPlugin) return;
    appliedDefault.current = selectedPlugin;
    setUrl(known);
  }, [descriptor, selectedPlugin, source, url]);
  /**
   * Try once, automatically, when the form opens with a usable address.
   *
   * Guarded by a ref rather than state so it cannot loop: the fetch updates
   * `models`, which re-renders, and a state-based guard would fire again on the
   * next render. A hand-typed endpoint (no preset) still gets the button.
   */
  const autoFetched = useRef(false);
  useEffect(() => {
    if (autoFetched.current) return;
    if (source) return;
    if (!url.trim() || !selectedPlugin) return;
    // Wait for the plugin descriptor: without it the adapter id is unknown and the
    // probe would run against the passthrough plugin for a platform that has its
    // own.
    if (!descriptor) return;
    autoFetched.current = true;
    void fetchModels();
    // `fetchModels` closes over the current url/secret; re-running on every change
    // would fire a request per keystroke.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [descriptor, selectedPlugin, source, url]);
  // A closed model list is a set of choices, not a text box. Typing a name that
  // is not on it fails at save time with PLUGIN_MODEL_NOT_ALLOWED, which the
  // operator cannot act on from a free-text field.
  const pickFixed = (model: string, checked: boolean) => {
    const next = checked ? [...modelList, model] : modelList.filter(item => item !== model);
    setModels(next.join('\n'));
  };
  function changePlugin(id: string) {
    setPluginId(id); setSecret(''); setPluginChanged(true); setClearSecret(Boolean(source?.has_secret));
    // Switching adapter replaces the destination with the new profile's own
    // origin; keeping the previous vendor's URL would send the credential to the
    // wrong host.
    const next = availablePlugins.find(plugin => plugin.id === id);
    const known = defaultBaseUrl(next);
    if (known) setUrl(known); else if (!source) setUrl('');
    const nextFixed = fixedModels(next);
    if (nextFixed.length) setModels(nextFixed.join('\n'));
  }
  const [validation, setValidation] = useState<MessageKey | null>(null);
  /**
   * Fetch the model list from the endpoint.
   *
   * Adding a source used to require retyping every model id even though the
   * endpoint will list them on request. Called once when a platform is picked,
   * and available as a button for a hand-typed address or after fixing a typo.
   * It never blocks saving: a failed fetch leaves whatever is in the box.
   */
  async function fetchModels() {
    if (!url.trim() || modelFetch.state === 'running') return;
    setModelFetch({ state: 'running', count: 0 });
    try {
      const report = await api.probeModels({
        provider_id: preset?.id ?? null,
        base_url: url.trim(),
        plugin_id: selectedPlugin || null,
        // The credential is used for this one call and never stored. Sending it
        // matters: a keyed endpoint answers 401 without it, so the fetch would
        // fail for every keyed source and look like a broken button.
        secret: secret.trim() || null,
        allow_private: allowPrivate,
      });
      if (report.status === 'ok' && report.models.length) {
        setModels(report.models.join('\n'));
        setModelFetch({ state: 'done', count: report.models.length });
      } else {
        setModelFetch({ state: 'failed', count: 0, error: report.error_code ?? undefined });
      }
    } catch (error) {
      setModelFetch({ state: 'failed', count: 0, error: error instanceof Error ? error.message : undefined });
    }
  }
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
    const modelList = parseModels(models);
    if (modelList.some(model => model.includes('@'))) { setValidation('invalidModel'); return; }
    if (verification.enabled && (source?.is_demo || !validVerificationSelection(verification.models, modelList))) { setValidation('verificationInvalid'); return; }
    const savedVerification = { enabled: !source?.is_demo && verification.enabled, models: verification.models.filter(model => modelList.includes(model)).slice(0, 20) };
    mutation.mutate({ name: name.trim(), base_url: url.trim(), auth_kind: auth, plugin_id: selectedPlugin,
      // Only a new source records its catalogue origin; an edit keeps whatever is
      // stored, so renaming a source cannot silently relink it to a plugin.
      // Sent on both create and edit: relinking a hand-typed source to the
      // platform it actually targets is a legitimate correction, and clearing it
      // is too.
      provider_id: providerId || null,
      enabled, allow_private: allowPrivate,
      models: modelList, secret: secret.trim() || undefined, clear_secret: clearSecret,
      ...(adjustments ? { adjustments } : {}),
      ...(!source || verificationEdit || verificationQuery.data ? { verification: savedVerification } : {}) });
  }
  // A drawer, matching the picker that leads here. A centred dialog for the second
  // step of a two-step flow made the flow look like two unrelated features.
  return <Drawer title={t(source ? 'editSource' : 'addSource')} onClose={onClose} busy={mutation.isPending} wide testId="source-form-drawer">
    <form className="stack" data-testid="source-form" onSubmit={submit}>
      <fieldset disabled={mutation.isPending} className="form-grid">
        <Field label={t('sourceName')}><input data-testid="source-name" autoFocus value={name} onChange={event => setName(event.target.value)} placeholder={t('namePlaceholder')} required maxLength={120} /></Field>
        {/* The platform and the adapter are decisions, not inputs: a catalogue
            entry already names both. Asking again is the duplicate entry point the
            operator objected to, so a narrowed form shows them read-only and only
            a full form (edit, or a custom endpoint) lets them change. */}
        {shape !== 'full'
          ? <div className="span-all source-fixed">
            {preset
              ? <>
                <p className="hint">{t('sourceFixedPlatform', { platform: pluginText(presetName, language, providerId) })}</p>
                <p className="hint">{t('sourceFixedAdapter', { adapter: sanitize(selectedPlugin) })}</p>
              </>
              /* A hand-typed endpoint has no platform, so the adapter is the one
                 decision it cannot inherit. It gets the same select it would have
                 had on the full form, in the same place, without the other fields
                 that only an edit needs. */
              : <Field label={t('plugin')} hint={t('pluginHint')}>
                <select data-testid="source-plugin" value={selectedPlugin} onChange={event => changePlugin(event.target.value)} disabled={!catalogReady || !selectablePlugins.length}>
                  {!selectablePlugins.some(plugin => plugin.id === selectedPlugin) && <option disabled value={selectedPlugin}>{selectedPlugin ? t('pluginCurrentUnavailable', { id: sanitize(selectedPlugin) }) : t('pluginChoose')}</option>}
                  {selectablePlugins.map(plugin => <option key={plugin.id} value={plugin.id}>{pluginText(plugin.name_i18n, language, plugin.name)} · {sanitize(plugin.id)}</option>)}
                </select>
              </Field>}
            {/* How the credential is sent belongs on every shape that has one: it is
                the adapter's decision, and it reads the same whether the source came
                from the catalogue or was typed by hand. */}
            {shape !== 'keyless' && <p className="hint" data-testid="auth-placement-hint">{authHint}</p>}
            {shape === 'keyless' && <p className="hint">{t('sourceKeylessNoCredential')}</p>}
            {shape === 'driven' && <p className="notice notice-warning">{t('sourceNeedsLogin')}</p>}
            {plugins.error && <><ErrorNotice error={plugins.error} retry={() => { void plugins.refetch(); }} /><p className="hint">{t('pluginListUnavailable')}</p></>}
            {schemaUnsupported && <p role="alert" className="notice notice-error">{t('pluginUnsupportedFields')}</p>}
            {descriptor?.unavailable_reason && <p className="notice notice-warning">{sanitize(descriptor.unavailable_reason)}</p>}
          </div>
          : <>
            <div className="span-all"><Field label={t('sourceProvider')} hint={t('sourceProviderHint')}>
              <select data-testid="source-provider" value={providerId} onChange={event => setProviderId(event.target.value)}>
                <option value="">{t('sourceProviderNone')}</option>
                {providers.data?.providers.map(provider => <option key={provider.id} value={provider.id}>
                  {pluginText(provider.name, language, provider.id)}
                </option>)}
              </select>
            </Field></div>
            <div className="span-all"><Field label={t('plugin')} hint={t('pluginHint')}>
          <select data-testid="source-plugin" value={selectedPlugin} onChange={event => changePlugin(event.target.value)} disabled={!catalogReady || !selectablePlugins.length}>
            {!selectablePlugins.some(plugin => plugin.id === selectedPlugin) && <option disabled value={selectedPlugin}>{selectedPlugin ? t('pluginCurrentUnavailable', { id: sanitize(selectedPlugin) }) : t('pluginChoose')}</option>}
            {selectablePlugins.map(plugin => <option key={plugin.id} value={plugin.id}>{pluginText(plugin.name_i18n, language, plugin.name)} · {sanitize(plugin.id)}</option>)}
          </select>
        </Field>
          {source && source.plugin_id !== selectedPlugin && <p className="hint">{t('pluginChangeResetsVerification')}</p>}
          {plugins.error && <><ErrorNotice error={plugins.error} retry={() => { void plugins.refetch(); }} /><p className="hint">{t('pluginListUnavailable')}</p></>}
          {schemaUnsupported && <p role="alert" className="notice notice-error">{t('pluginUnsupportedFields')}</p>}
          {descriptor?.unavailable_reason && <p className="notice notice-warning">{sanitize(descriptor.unavailable_reason)}</p>}
        </div>
          </>}
        {/* A keyless lane still confirms its address; only the credential field is
            absent, because there is none to enter. */}
        <PluginFields fields={fields} values={values} auth={auth} hasStoredSecret={retainSecret} pluginId={selectedPlugin} plugin={descriptor} hideCredential={shape === 'keyless'} onChange={(binding, value) => {
          if (binding === 'base_url') setUrl(String(value));
          else if (binding === 'allow_private') setAllowPrivate(Boolean(value));
          else { setSecret(String(value)); if (value) setClearSecret(false); }
        }} />
        {source?.has_secret && <label className="check-label span-all"><input type="checkbox" checked={clearSecret} disabled={pluginChanged} onChange={event => { setClearSecret(event.target.checked); if (event.target.checked) setSecret(''); }} />{t('clearSecret')}</label>}
        {lockedModels.length
          ? <div className="span-all"><Field label={t('manualModels')} hint={t('modelsFixedHint')}>
            <div className="model-picks" data-testid="source-models-fixed">
              {lockedModels.map(model => <label className="check-label" key={model}><input type="checkbox" checked={modelList.includes(model)} onChange={event => pickFixed(model, event.target.checked)} /><code>{sanitize(model)}</code></label>)}
            </div>
          </Field></div>
          : <div className="span-all"><Field label={t('manualModels')} hint={t('modelsHint')}>
            <textarea data-testid="source-models" rows={3} value={models} onChange={event => setModels(event.target.value)} placeholder="gpt-4o-mini" spellCheck={false} />
            <div className="model-fetch">
              <button type="button" className="button button-small" data-testid="fetch-models"
                onClick={() => { void fetchModels(); }}
                disabled={modelFetch.state === 'running' || !url.trim() || mutation.isPending}>
                {t(modelFetch.state === 'running' ? 'fetchModelsRunning' : 'fetchModels')}
              </button>
              {/* State is stated, not implied by a spinner: "got 91 from the
                  endpoint" and "could not reach it, using the catalogue list" are
                  different situations and the operator acts differently. */}
              {modelFetch.state === 'done' && <span className="hint" data-testid="fetch-models-ok">
                {t('fetchModelsOk', { count: modelFetch.count })}
              </span>}
              {modelFetch.state === 'failed' && <span className="hint" data-testid="fetch-models-failed">
                {t('fetchModelsFailed', { code: sanitize(modelFetch.error ?? '') })}
              </span>}
            </div>
          </Field></div>}
        <div className="span-all stack"><h3>{t('verificationTitle')}</h3><p className="hint">{t('verificationCost')}</p>
          {verificationQuery.error && <ErrorNotice error={verificationQuery.error} />}
          <label className="check-label"><input type="checkbox" checked={verification.enabled && !source?.is_demo} disabled={Boolean(source?.is_demo || (source && !verificationQuery.data))} onChange={event => setVerificationEdit({ ...verification, enabled: event.target.checked })} />{t('verificationAutomatic')}</label>
          <ModelSelection models={modelList} selected={verification.models} disabled={Boolean(source?.is_demo || (source && !verificationQuery.data))} onChange={models => setVerificationEdit({ ...verification, models })} />
        </div>
        <label className="check-label span-all"><input type="checkbox" checked={enabled} onChange={event => setEnabled(event.target.checked)} />{t('sourceEnabled')}</label>
        {descriptor?.source_schema?.fields.some(field => fieldBinding(field) === 'allow_private') && (
          // A private-network opt-in loosens a security guard rather than
          // describing the upstream, so it belongs behind a disclosure. It used
          // to sit between the URL and the key, where it reads like a normal
          // field and invites a careless tick.
          <details className="span-all advanced"><summary>{t('advancedOptions')}</summary>
            <label className="check-label"><input data-testid="source-private" type="checkbox" checked={allowPrivate} onChange={event => setAllowPrivate(event.target.checked)} />{t('privateNetwork')}</label>
            <p className="hint">{t('privateHint')}</p>
            <AdjustmentEditor rules={adjustments ?? []} onChange={setAdjustments} />
          </details>
        )}
      </fieldset>
      {validation && <p role="alert" className="notice notice-error">{t(validation)}</p>}{mutation.error && <ErrorNotice error={mutation.error} />}
      <div className="actions form-actions"><button type="button" className="button" onClick={onClose} disabled={mutation.isPending}>{t('cancel')}</button><button data-testid="source-save" className="button button-primary" disabled={mutation.isPending || !name.trim() || !safePlugin}>{t(mutation.isPending ? 'saving' : source ? 'save' : 'addSource')}</button></div>
    </form>
  </Drawer>;
}
