import { Field } from './UI';
import { usePreferences } from './Preferences';
import { fieldBinding, pluginText, unsupportedFields, type HostFieldValues } from '../lib/pluginFields';
import type { AuthKind, PluginField } from '../lib/types';

export interface PluginFieldsProps {
  fields: PluginField[]; values: HostFieldValues; auth: AuthKind; hasStoredSecret: boolean;
  onChange: (binding: keyof HostFieldValues, value: string | boolean) => void;
}
/** Deliberately bounded: unsupported fields are visible but never accepted or persisted. */
export function PluginFields({ fields, values, auth, hasStoredSecret, onChange }: PluginFieldsProps) {
  const { t, language } = usePreferences();
  const unsupported = unsupportedFields(fields);
  return <>{fields.map((field, index) => {
    const binding = fieldBinding(field);
    const supported = !unsupported.includes(field);
    const label = `${pluginText(field.label, language, field.id)}${field.required ? ` · ${t('required')}` : ''}`;
    const hint = pluginText(field.description, language);
    if (!supported || !binding) return <div className="span-all" key={`${field.id}-${index}`}><Field label={label} hint={t('pluginUnsupportedFields')}><input disabled value="" readOnly /></Field></div>;
    if (binding === 'allow_private') return <div className="span-all" key={`${field.id}-${index}`}><label className="check-label"><input data-testid="source-private" type="checkbox" checked={values.allow_private} onChange={event => onChange(binding, event.target.checked)} />{label}</label><p className="hint">{hint || t('privateHint')}</p></div>;
    const secret = binding === 'secret';
    return <div className="span-all" key={`${field.id}-${index}`}><Field label={label} hint={hint || t(secret ? 'secretHint' : 'urlHint')}>
      <input aria-label={label} data-testid={secret ? 'source-secret' : 'source-url'} type={secret ? 'password' : field.kind === 'url' ? 'url' : 'text'}
        value={values[binding]} onChange={event => onChange(binding, event.target.value)}
        required={secret ? auth === 'bearer' && !hasStoredSecret : true} disabled={secret && auth === 'none'}
        autoComplete={secret ? 'new-password' : 'off'} spellCheck={false}
        placeholder={secret ? t(hasStoredSecret ? 'secretStored' : 'secretAbsent') : 'https://api.example.com/v1'} />
    </Field></div>;
  })}</>;
}
