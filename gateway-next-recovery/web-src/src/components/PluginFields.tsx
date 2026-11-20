import { Field } from './UI';
import { usePreferences } from './Preferences';
import { credentialShape, fieldBinding, pluginText, unsupportedFields, type HostFieldValues } from '../lib/pluginFields';
import type { AuthKind, Plugin, PluginField } from '../lib/types';

export interface PluginFieldsProps {
  fields: PluginField[]; values: HostFieldValues; auth: AuthKind; hasStoredSecret: boolean;
  /** The selected profile, so the credential control can match its shape. */
  pluginId: string; plugin: Plugin | undefined;
  onChange: (binding: keyof HostFieldValues, value: string | boolean) => void;
  /**
   * Render the address and the private-network opt-in but not the secret field.
   *
   * A keyless lane still has an address to confirm. Hiding the whole block
   * removed the URL input as well, which made the form unsubmittable — the
   * failure only showed up by actually clicking through the flow.
   */
  hideCredential?: boolean;
}
/** Deliberately bounded: unsupported fields are visible but never accepted or persisted. */
export function PluginFields({ fields, values, auth, hasStoredSecret, pluginId, plugin, onChange, hideCredential = false }: PluginFieldsProps) {
  const { t, language } = usePreferences();
  const unsupported = unsupportedFields(fields);
  const shape = credentialShape(pluginId, plugin);
  return <>{fields.map((field, index) => {
    const binding = fieldBinding(field);
    const supported = !unsupported.includes(field);
    const label = `${pluginText(field.label, language, field.id)}${field.required ? ` · ${t('required')}` : ''}`;
    const hint = pluginText(field.description, language);
    if (!supported || !binding) return <div className="span-all" key={`${field.id}-${index}`}><Field label={label} hint={t('pluginUnsupportedFields')}><input disabled value="" readOnly /></Field></div>;
    // The private-network opt-in is rendered by the form, inside its advanced
    // disclosure: it loosens an SSRF guard, so it does not sit among the
    // connection fields where a stray tick looks harmless.
    if (binding === 'allow_private') return null;

    // An anonymous lane has nothing to type. Showing a disabled password box
    // makes operators think a credential is missing, so say it is not needed.
    // Only the credential field changes: the base URL is still required.
    if (shape === 'none' && binding === 'secret') {
      return <div className="span-all" key={`${field.id}-${index}`}>
        <div className="field-note" data-testid="credential-not-needed">
          <strong>{t('credentialNotNeeded')}</strong>
          <p className="hint">{hint}</p>
        </div>
      </div>;
    }
    // Every profile stores its secret in the same slot; only the control and its
    // wording change with the shape the platform expects.
    const multiLine = shape === 'cookie' || shape === 'json';
    const optional = shape === 'optional';
    const placeholder = t(hasStoredSecret
      ? 'secretStored'
      : shape === 'cookie' ? 'credentialPlaceholderCookie'
        : shape === 'json' ? 'credentialPlaceholderJson'
          : shape === 'pair' ? 'credentialPlaceholderPair'
            : 'secretAbsent');
    const shapeHint = t(
      shape === 'cookie' ? 'credentialHintCookie'
        : shape === 'json' ? 'credentialHintJson'
          : shape === 'pair' ? 'credentialHintPair'
            : optional ? 'credentialHintOptional'
              : 'secretHint');
    const showsSecret = !optional || auth !== 'none';
    if (binding === 'base_url') {
      // When the manifest default is already in the field, a hint that repeats
      // the same URL adds a line of noise under every source. Show the hint only
      // when it says something the value does not.
      const urlHint = hint && hint.trim() !== values.base_url.trim() ? hint : t('urlHint');
      return <div className="span-all" key={`${field.id}-${index}`}>
        <Field label={label} hint={urlHint}>
          <input data-testid="source-url" aria-label={label} type="url" value={values.base_url}
            onChange={event => onChange('base_url', event.target.value)} required
            autoComplete="off" spellCheck={false} placeholder="https://api.example.com/v1" />
        </Field>
      </div>;
    }
    // A credential field on a keyless lane: nothing to type, so nothing to render.
    if (hideCredential) return null;
    return <div className="span-all" key={`${field.id}-${index}`}>
      <Field label={optional && !showsSecret ? `${pluginText(field.label, language, field.id)} · ${t('optional')}` : label} hint={hint || shapeHint}>
        {showsSecret && (multiLine
          ? <textarea data-testid="source-secret" aria-label={label} rows={shape === 'json' ? 4 : 3}
            value={values.secret} onChange={event => onChange('secret', event.target.value)}
            required={!optional && field.required && !hasStoredSecret} placeholder={placeholder}
            autoComplete="off" spellCheck={false} />
          : <input data-testid="source-secret" aria-label={label} type="password"
            value={values.secret} onChange={event => onChange('secret', event.target.value)}
            required={!optional && field.required && !hasStoredSecret} autoComplete="new-password" spellCheck={false}
            placeholder={placeholder} />)}
        {optional && !showsSecret && <p className="hint">{t('credentialHintOptional')}</p>}
      </Field>
    </div>;
  })}</>;
}
