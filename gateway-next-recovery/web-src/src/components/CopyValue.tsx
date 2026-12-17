import { useRef, useState } from 'react';
import { Check, Copy } from 'lucide-react';
import { usePreferences } from './Preferences';
export interface CopyValueProps { value: string; label: string; secret?: boolean }
export function CopyValue({ value, label, secret = false }: CopyValueProps) {
  const { t } = usePreferences();
  const ref = useRef<HTMLTextAreaElement>(null);
  const [result, setResult] = useState<'idle' | 'copied' | 'fallback'>('idle');
  async function copy() {
    try {
      if (!navigator.clipboard?.writeText) throw new Error('Clipboard unavailable');
      await navigator.clipboard.writeText(value);
      setResult('copied');
    } catch {
      ref.current?.focus(); ref.current?.select();
      let copied = false;
      try { copied = document.execCommand('copy'); } catch { /* Manual selection remains available. */ }
      setResult(copied ? 'copied' : 'fallback');
    }
  }
  return <div className="copy-value"><div className="copy-row"><textarea ref={ref} aria-label={label} readOnly value={value} rows={secret ? 2 : Math.min(12, Math.max(1, value.split('\n').length))} spellCheck={false} autoComplete="off" />
    <button className="button" onClick={() => { void copy(); }} type="button" aria-label={`${t('copy')} ${label}`}>{result === 'copied' ? <Check size={16} /> : <Copy size={16} />}{t(result === 'copied' ? 'copied' : 'copy')}</button>
  </div>{result === 'fallback' && <p className="hint" role="status">{t('copyFallback')}</p>}</div>;
}
