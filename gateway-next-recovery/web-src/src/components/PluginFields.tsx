import { Field } from './UI';
import { usePreferences } from './Preferences';
import { fieldBinding, pluginText, unsupportedFields, type HostFieldValues } from '../lib/pluginFields';
import type { AuthKind, PluginField } from '../lib/types';

export interface PluginFieldsProps {
  fields: PluginField[]; values: HostFieldValues; auth: AuthKind; hasStoredSecret: boolean;
  onChange: (binding: keyof HostFieldValues, value: string | boolean) => void;
}
/** Deliberately bounded: unsupported fields are visible but never accepted or persisted. */
/** 凭据形状判断：密钥框是 password 类型，粘进一长串之后什么都看不见，
 *  用户没法确认「我粘的是 Cookie 还是 Key」。这里只描述形状，不校验内容，
 *  也不把值写进任何日志或 DOM 文本（只报字符数与类型名）。 */
function guessSecretKind(raw: string): string {
  const v = raw.trim();
  if (!v) return '';
  if (v.startsWith('{') || v.startsWith('[')) return 'JSON';
  if (/^(sk-|gwk_|Bearer\s)/i.test(v)) return 'Key';
  const pairs = v.split(';').filter((x) => x.includes('=') && x.indexOf('=') > 0).length;
  if (pairs >= 2) return 'Cookie';
  if (v.length > 200) return 'Token';
  return '';
}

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
    const secretRaw = secret ? String(values[binding] ?? '') : '';
    const kind = secret ? guessSecretKind(secretRaw) : '';
    return <div className="span-all" key={`${field.id}-${index}`}><Field label={label} hint={hint || t(secret ? 'secretHint' : 'urlHint')}>
      <input aria-label={label} data-testid={secret ? 'source-secret' : 'source-url'} type={secret ? 'password' : field.kind === 'url' ? 'url' : 'text'}
        value={values[binding]} onChange={event => onChange(binding, event.target.value)}
        required={secret ? auth === 'bearer' && !hasStoredSecret : true} disabled={secret && auth === 'none'}
        autoComplete={secret ? 'new-password' : 'off'} spellCheck={false}
        placeholder={secret ? t(hasStoredSecret ? 'secretStored' : 'secretAbsent') : 'https://api.example.com/v1'} />
      {secret && secretRaw.trim() !== '' && (
        <p className="hint" data-testid="secret-detected" role="status">
          {t('secretDetected', { count: secretRaw.trim().length, kind: kind || '—' })}
        </p>
      )}
    </Field></div>;
  })}</>;
}
