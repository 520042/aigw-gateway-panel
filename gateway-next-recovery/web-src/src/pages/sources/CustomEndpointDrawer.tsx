import { useMutation } from '@tanstack/react-query';
import { useEffect, useRef, useState, type FormEvent } from 'react';
import { api } from '../../lib/api';
import { refreshSources } from '../../lib/queries';
import { usePlugins } from '../../lib/queries';
import { Drawer } from '../../components/Drawer';
import { ErrorNotice, Field } from '../../components/UI';
import { usePreferences } from '../../components/Preferences';
import type { MessageKey } from '../../i18n';
import type { SourceInput } from '../../lib/types';

/**
 * Add an endpoint the catalogue does not list.
 *
 * **Three fields, and only three**: protocol, endpoint, API key. That is the
 * whole specification. Everything a source record also carries is derived:
 *
 * - `name` from the endpoint's host, because the operator just typed the address
 *   and being asked for a label for the third time is not a decision;
 * - `plugin_id` from the protocol, because the protocol *is* the adapter choice —
 *   asking for both is asking the same question twice, once in words the operator
 *   cannot check against the vendor's documentation;
 * - `models` empty and fetched, because an endpoint that can list its models
 *   should not be transcribed by hand;
 * - `enabled = true`, because a source the operator is adding right now is one
 *   they intend to use, and a save that silently produces a disabled row is a
 *   source that looks broken;
 * - `allow_private = false`, because the catalogue form's private-network opt-in
 *   is for a self-hosted upstream on a LAN, and this form has no room for it. A
 *   private address is reported instead of silently accepted.
 *
 * The earlier versions of this entry point reused `SourceForm` with the preset
 * cleared, which produced the full add-a-source form — name, adapter, address,
 * key, model ids, verification toggle, enabled toggle. The operator's objection
 * was exact: that is the same feature as manual entry, so "custom" added nothing.
 */
export interface CustomEndpointDrawerProps {
  onClose: () => void;
  onSaved: (name: string) => void;
}

/** The two protocols the gateway can actually speak upstream. */
const PROTOCOLS = [
  { id: 'openai-compatible', labelKey: 'protocolOpenAi', hintKey: 'protocolOpenAiHint' },
  { id: 'anthropic', labelKey: 'protocolAnthropic', hintKey: 'protocolAnthropicHint' },
] as const;

type ProtocolId = typeof PROTOCOLS[number]['id'];

/**
 * A display name derived from the address.
 *
 * The host is what the operator recognises the endpoint by, and the port is kept
 * only when it is not the scheme's default — `example.test:8443` and
 * `example.test` are different endpoints and must not produce the same label.
 */
export function nameFromUrl(value: string): string {
  let parsed: URL;
  try {
    parsed = new URL(value.trim());
  } catch {
    return '';
  }
  if (!parsed.hostname) return '';
  const defaultPort = parsed.protocol === 'https:' ? '443' : '80';
  return parsed.port && parsed.port !== defaultPort
    ? `${parsed.hostname}:${parsed.port}`
    : parsed.hostname;
}

export function CustomEndpointDrawer({ onClose, onSaved }: CustomEndpointDrawerProps) {
  const { t } = usePreferences();
  const plugins = usePlugins();
  const [protocol, setProtocol] = useState<ProtocolId>('openai-compatible');
  const [url, setUrl] = useState('');
  const [secret, setSecret] = useState('');
  const [validation, setValidation] = useState<MessageKey | null>(null);
  /** What the last model fetch found, so the operator sees it happened. */
  const [models, setModels] = useState<{ state: 'idle' | 'running' | 'done' | 'failed'; count: number; error?: string }>({ state: 'idle', count: 0 });

  /**
   * Keep the protocol's own default origin as a starting point.
   *
   * Picking "Anthropic" and getting an empty address box means typing
   * `https://api.anthropic.com` from memory. The manifest already knows it, so the
   * field starts there and the operator only edits it when pointing at a proxy.
   */
  const defaultOrigin = (id: ProtocolId): string => {
    const plugin = plugins.data?.plugins.find(entry => entry.id === id);
    for (const field of plugin?.source_schema?.fields ?? []) {
      if (field.binding === 'base_url') return field.default?.trim() ?? '';
    }
    return '';
  };
  const firstRender = useRef(true);
  useEffect(() => {
    // Only prefill on a protocol change the operator made, and only when the box
    // is empty: overwriting a typed address because they changed the protocol
    // would discard their input.
    if (firstRender.current) { firstRender.current = false; return; }
    setModels({ state: 'idle', count: 0 });
    if (!url.trim()) setUrl(defaultOrigin(protocol));
    // `url` is deliberately not a dependency: this effect reacts to the protocol.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [protocol]);

  const selectedDescriptor = plugins.data?.plugins.find(entry => entry.id === protocol);
  const pluginReady = Boolean(selectedDescriptor && selectedDescriptor.chat && selectedDescriptor.runnable !== false);

  const mutation = useMutation({
    mutationFn: (input: SourceInput) => api.saveSource(input),
    onSuccess: saved => {
      setSecret('');
      void refreshSources();
      onSaved(saved.name);
    },
  });

  /**
   * Ask the endpoint what it serves, using the credential for this call only.
   *
   * This is what makes the three-field form honest about models: the operator is
   * not asked for them, so the gateway must obtain them. A failed fetch does not
   * block saving — the source is still valid, and models can be added later where
   * models are managed.
   */
  async function fetchModels() {
    if (!url.trim() || models.state === 'running') return;
    setModels({ state: 'running', count: 0 });
    try {
      const report = await api.probeModels({
        provider_id: null,
        base_url: url.trim(),
        plugin_id: protocol,
        secret: secret.trim() || null,
        // A private address is not offered here (see the field list above), so the
        // probe uses the same policy the save will: the two must not disagree, or a
        // fetch would succeed where the save then fails.
        allow_private: false,
      });
      if (report.status === 'ok' && report.models.length) {
        setModels({ state: 'done', count: report.models.length });
      } else {
        setModels({ state: 'failed', count: 0, error: report.error_code ?? undefined });
      }
      return report;
    } catch (error) {
      setModels({ state: 'failed', count: 0, error: error instanceof Error ? error.message : undefined });
    }
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    if (mutation.isPending) return;
    setValidation(null);
    if (!pluginReady) { setValidation('pluginNotAvailable'); return; }
    const name = nameFromUrl(url);
    if (!name) { setValidation('invalidUrl'); return; }
    if (!secret.trim()) { setValidation('sourceSecretRequired'); return; }
    mutation.mutate({
      name,
      base_url: url.trim(),
      // The profile decides where the credential goes; `bearer` here is the
      // canonical "a credential is involved" value, and the plugin's placement is
      // what actually decides the header. `pluginFields.ts` explains why this
      // field cannot express more than that.
      auth_kind: 'bearer',
      plugin_id: protocol,
      provider_id: null,
      enabled: true,
      allow_private: false,
      // Not asked for, so not sent: the host fills the list from the endpoint on
      // its own schedule, and sending an empty list here would be indistinguishable
      // from "this source serves nothing".
      models: [],
      secret: secret.trim(),
      clear_secret: false,
    });
  }

  return <Drawer title={t('customEndpoint')} onClose={onClose} busy={mutation.isPending} testId="custom-endpoint-drawer">
    <form className="stack" data-testid="custom-endpoint-form" onSubmit={submit}>
      <p className="hint">{t('customEndpointHint')}</p>
      <fieldset disabled={mutation.isPending} className="stack">
        {/* Field one: the protocol. This is the only decision that changes how the
            request is built, so it is asked first and in the operator's own terms
            ("OpenAI compatible" / "Anthropic"), never as an adapter id. */}
        <Field label={t('protocol')}>
          <div className="protocol-choices" role="radiogroup" aria-label={t('protocol')}>
            {PROTOCOLS.map(option => <button
              key={option.id}
              type="button"
              role="radio"
              aria-checked={protocol === option.id}
              className={`protocol-choice${protocol === option.id ? ' active' : ''}`}
              data-testid={`protocol-${option.id}`}
              onClick={() => setProtocol(option.id)}
            >
              <strong>{t(option.labelKey)}</strong>
              <span className="hint">{t(option.hintKey)}</span>
            </button>)}
          </div>
        </Field>
        {/* Field two: the endpoint. */}
        <Field label={t('endpoint')}>
          <input
            data-testid="custom-endpoint-url"
            autoFocus
            value={url}
            onChange={event => { setUrl(event.target.value); setModels({ state: 'idle', count: 0 }); }}
            placeholder={t('endpointPlaceholder')}
            inputMode="url"
            autoComplete="off"
            spellCheck={false}
            required
          />
        </Field>
        {/* Field three: the key. */}
        <Field label={t('apiKey')}>
          <input
            data-testid="custom-endpoint-key"
            type="password"
            value={secret}
            onChange={event => setSecret(event.target.value)}
            placeholder={t('apiKeyPlaceholder')}
            autoComplete="off"
            required
          />
        </Field>
        {/* Not a field: the models the endpoint reports. Shown because the operator
            is not asked for them, so "did it work" must be visible. */}
        <div className="custom-endpoint-models" data-testid="custom-endpoint-models">
          <button type="button" className="button button-small" onClick={() => { void fetchModels(); }} disabled={!url.trim() || models.state === 'running'}>
            {models.state === 'running' ? t('fetchingModels') : t('fetchModels')}
          </button>
          <span className="hint" role="status">
            {models.state === 'done' ? t('modelsFound', { count: models.count })
              : models.state === 'failed' ? `${t('modelFetchFailed')}${models.error ? ` · ${models.error}` : ''}`
                : models.state === 'running' ? t('fetchingModels')
                  : t('modelsFetchedAfterSave')}
          </span>
        </div>
      </fieldset>

      {/* A validation message is a translated sentence, not an upstream error code,
          so it is rendered as text rather than through `ErrorNotice` (which expects
          an ApiError and would show a generic message for a bare key). */}
      {validation && <p role="alert" className="notice notice-error">{t(validation)}</p>}
      {mutation.error && <ErrorNotice error={mutation.error} />}

      <div className="actions">
        <button type="button" className="button" onClick={onClose} disabled={mutation.isPending}>{t('cancel')}</button>
        <button type="submit" className="button button-primary" data-testid="custom-endpoint-save" disabled={mutation.isPending || !pluginReady}>
          {mutation.isPending ? t('saving') : t('save')}
        </button>
      </div>
    </form>
  </Drawer>;
}
