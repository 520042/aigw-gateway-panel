import { useState, type ReactNode } from 'react';
import { usePreferences } from './Preferences';

const PAGE_SIZE = 40;

/** Keep long provider lists bounded; the caller filters the full list first. */
export function ModelPages<T>({ rows, children }: {
  rows: readonly T[];
  children: (rows: readonly T[]) => ReactNode;
}) {
  const { t } = usePreferences();
  const [index, setIndex] = useState(0);
  const last = Math.max(0, Math.ceil(rows.length / PAGE_SIZE) - 1);
  const page = Math.min(index, last);
  const start = page * PAGE_SIZE;
  const end = Math.min(start + PAGE_SIZE, rows.length);

  return <>
    {children(rows.slice(start, end))}
    {last > 0 && <div className="model-list-tools model-page-controls" role="group" aria-label={t('modelPages')}>
      <button type="button" className="button button-small" disabled={page === 0}
        onClick={() => setIndex(page - 1)}>{t('modelPagePrevious')}</button>
      <span className="hint" role="status">{t('modelPageRange', { start: start + 1, end, total: rows.length })}</span>
      <button type="button" className="button button-small" disabled={page === last}
        onClick={() => setIndex(page + 1)}>{t('modelPageNext')}</button>
    </div>}
  </>;
}
