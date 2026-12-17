import { useMemo, useRef, useState } from 'react';
import { Plus, Search } from 'lucide-react';
import { usePreferences } from '../../components/Preferences';
import { sanitize } from '../../lib/format';
import type { CatalogueConnection } from '../../lib/types';

interface Candidate {
  connection: CatalogueConnection;
  model: CatalogueConnection['models'][number];
}

/**
 * One searchable list of every callable model, grouped nowhere and filtered as
 * the operator types.
 *
 * The old editor asked for a connection first and then for its models: with 30+
 * connections, finding a model meant remembering which connection served it.
 * This picker searches model id, display name and connection at once.
 */
export function ModelPicker({ catalogue, disabled, isMember, onPick }: {
  catalogue: CatalogueConnection[] | undefined;
  disabled?: boolean;
  isMember?: (sourceId: string, model: string) => boolean;
  onPick: (sourceId: string, model: string) => void;
}) {
  const { t } = usePreferences();
  const [query, setQuery] = useState('');
  const [open, setOpen] = useState(false);
  const input = useRef<HTMLInputElement | null>(null);
  const needle = query.trim().toLocaleLowerCase();

  const all = useMemo<Candidate[]>(() => {
    const out: Candidate[] = [];
    for (const connection of catalogue ?? []) {
      if (!connection.enabled
        || !connection.capabilities.includes('chat')
        || !connection.capabilities.includes('models')) continue;
      for (const model of connection.models) {
        if (model.status === 'deprecated') continue;
        out.push({ connection, model });
        if (out.length >= 5000) break;
      }
    }
    return out;
  }, [catalogue]);

  const matches = useMemo(() => {
    const hay = (candidate: Candidate) => [
      candidate.model.model,
      candidate.model.display_name ?? '',
      candidate.connection.display_name,
      candidate.connection.provider_id,
    ].join(' ').toLocaleLowerCase();
    const list = needle ? all.filter(candidate => hay(candidate).includes(needle)) : all;
    return list.slice(0, 40);
  }, [all, needle]);

  function pick(candidate: Candidate) {
    if (isMember?.(candidate.connection.id, candidate.model.model)) return;
    onPick(candidate.connection.id, candidate.model.model);
    setQuery('');
    setOpen(false);
  }

  return <div className="model-picker">
    <label className="search-field model-picker-input">
      <Search size={15} />
      <input ref={input} value={query} disabled={disabled}
        placeholder={t('groupSearchModel')}
        aria-label={t('groupSearchModel')}
        data-testid="model-picker-input"
        onFocus={() => setOpen(true)}
        onChange={event => { setQuery(event.target.value); setOpen(true); }}
        onBlur={() => window.setTimeout(() => setOpen(false), 120)}
        onKeyDown={event => {
          if (event.key === 'Enter' && matches.length) {
            event.preventDefault();
            pick(matches[0]);
          }
          if (event.key === 'Escape') setOpen(false);
        }} />
    </label>
    {open && <div className="model-picker-list" role="listbox" aria-label={t('groupSearchModel')}>
      <p className="hint model-picker-count">
        {t('groupPickerResults', { shown: matches.length, total: needle ? all.filter(candidate =>
          [candidate.model.model, candidate.model.display_name ?? '', candidate.connection.display_name, candidate.connection.provider_id]
            .join(' ').toLocaleLowerCase().includes(needle)).length : all.length })}
      </p>
      {!matches.length && <p className="hint">{t('groupPickerEmpty')}</p>}
      {matches.map(candidate => {
        const key = `${candidate.connection.id}:${candidate.model.model}`;
        const already = isMember?.(candidate.connection.id, candidate.model.model) ?? false;
        return <button key={key} type="button" role="option" aria-selected={already}
          className="model-picker-option" disabled={already}
          data-testid={`model-picker-option-${candidate.connection.id}-${candidate.model.model}`}
          onMouseDown={event => event.preventDefault()}
          onClick={() => pick(candidate)}>
          <span className="model-picker-model">
            <code>{sanitize(candidate.model.model)}</code>
            {candidate.model.display_name && <span className="hint">{sanitize(candidate.model.display_name)}</span>}
          </span>
          <span className="hint model-picker-source">{sanitize(candidate.connection.display_name)}</span>
          {candidate.model.free && <span className="model-picker-free">free</span>}
          <span className="model-picker-add" aria-hidden="true">{already ? '✓' : <Plus size={12} />}</span>
        </button>;
      })}
    </div>}
  </div>;
}
