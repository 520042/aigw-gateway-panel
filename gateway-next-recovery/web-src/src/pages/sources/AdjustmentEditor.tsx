import { useState } from 'react';
import { Plus, Trash2 } from 'lucide-react';
import { Field } from '../../components/UI';
import { usePreferences } from '../../components/Preferences';
import type { AdjustmentRule } from '../../lib/types';

export interface AdjustmentEditorProps {
  rules: AdjustmentRule[];
  onChange: (rules: AdjustmentRule[]) => void;
}

const MODES: AdjustmentRule['mode'][] = ['delete', 'set', 'rename'];

/**
 * Per-source request adjustments.
 *
 * The backend has supported `delete` / `set` / `rename` on a canonical request
 * field for a while, and the case that needs it is concrete: an upstream answers
 * 400 to `tools`, which makes the source unusable for any agent client. Without an
 * editor the only way to configure that was to call the API by hand, so the
 * capability existed and could not be reached.
 *
 * Deliberately three operations and one field at a time. A general rewrite
 * language would be able to change meaning silently, and a request-rewriting
 * feature that can silently change what the caller asked for is worse than none.
 */
export function AdjustmentEditor({ rules, onChange }: AdjustmentEditorProps) {
  const { t } = usePreferences();
  const [field, setField] = useState('');
  const [mode, setMode] = useState<AdjustmentRule['mode']>('delete');
  const [value, setValue] = useState('');
  const [to, setTo] = useState('');

  function add() {
    const name = field.trim();
    if (!name) return;
    // A rule that cannot work is not added: `set` without a value and `rename`
    // without a target would be stored and then rejected on every request, which
    // reads as a source that fails for no visible reason.
    if (mode === 'set' && !value.trim()) return;
    if (mode === 'rename' && !to.trim()) return;
    let parsed: unknown = undefined;
    if (mode === 'set') {
      // Accept JSON so a number or boolean is not silently stored as a string.
      try { parsed = JSON.parse(value); } catch { parsed = value; }
    }
    onChange([...rules, { field: name, mode, ...(mode === 'set' ? { value: parsed } : {}), ...(mode === 'rename' ? { to: to.trim() } : {}) }]);
    setField(''); setValue(''); setTo('');
  }

  return <div className="span-all stack" data-testid="adjustment-editor">
    <Field label={t('adjustmentsTitle')} hint={t('adjustmentsHint')}>
      <div className="adjustment-form">
        <input data-testid="adjustment-field" value={field} onChange={event => setField(event.target.value)} placeholder={t('adjustmentFieldPlaceholder')} aria-label={t('adjustmentField')} />
        <select data-testid="adjustment-mode" value={mode} onChange={event => setMode(event.target.value as AdjustmentRule['mode'])} aria-label={t('adjustmentMode')}>
          {MODES.map(option => <option key={option} value={option}>{t(option === 'delete' ? 'adjustmentDelete' : option === 'set' ? 'adjustmentSet' : 'adjustmentRename')}</option>)}
        </select>
        {mode === 'set' && <input data-testid="adjustment-value" value={value} onChange={event => setValue(event.target.value)} placeholder={t('adjustmentValuePlaceholder')} aria-label={t('adjustmentValue')} />}
        {mode === 'rename' && <input data-testid="adjustment-to" value={to} onChange={event => setTo(event.target.value)} placeholder={t('adjustmentToPlaceholder')} aria-label={t('adjustmentTo')} />}
        <button type="button" className="button button-small" data-testid="adjustment-add" onClick={add}><Plus size={14} />{t('adjustmentAdd')}</button>
      </div>
    </Field>
    {rules.length > 0 && <ul className="adjustment-list" data-testid="adjustment-list">
      {rules.map((rule, index) => <li key={`${rule.field}-${index}`}>
        <code>{rule.mode === 'delete' ? `delete ${rule.field}`
          : rule.mode === 'set' ? `${rule.field} = ${JSON.stringify(rule.value)}`
            : `rename ${rule.field} → ${rule.to ?? ''}`}</code>
        <button type="button" className="icon-button button-danger" aria-label={`${t('delete')} ${rule.field}`}
          onClick={() => onChange(rules.filter((_, at) => at !== index))}><Trash2 size={14} /></button>
      </li>)}
    </ul>}
  </div>;
}
