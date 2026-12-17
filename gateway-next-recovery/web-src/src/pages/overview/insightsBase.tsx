import type { InsightsWindowKey } from '../../lib/types';
import { usePreferences } from '../../components/Preferences';
import { sanitize } from '../../lib/format';

/** The window lengths the endpoint accepts, in the order the page offers them. */
export const WINDOW_OPTIONS: InsightsWindowKey[] = ['1h', '24h', '7d'];

/** Width of one duration bar, as a fraction of the slowest call in the strip. */
export function barFraction(durationMs: number, slowestMs: number): number {
  // A zero-width bar would be indistinguishable from "missing", so a call that
  // did happen always gets a visible mark.
  if (slowestMs <= 0) return 1;
  return Math.max(0.04, Math.min(1, durationMs / slowestMs));
}

/** Status colour class for a call. Mirrors the badges used elsewhere. */
export function statusTone(status: string): 'good' | 'bad' | 'warn' {
  if (status === 'success') return 'good';
  if (status === 'cancelled') return 'warn';
  return 'bad';
}

/**
 * The window switch.
 *
 * Extracted because both panels read the same window and must never disagree:
 * a strip showing one hour beside a table showing a day is the kind of mismatch
 * nobody notices until they are making a decision with it.
 */
export function WindowSwitch({ value, onChange }: {
  value: InsightsWindowKey;
  onChange: (next: InsightsWindowKey) => void;
}) {
  const { t } = usePreferences();
  const labels: Record<InsightsWindowKey, string> = {
    '1h': t('windowHour'), '24h': t('windowDay'), '7d': t('windowWeek'),
  };
  return <div className="window-switch" role="group" aria-label={t('insightsWindow')}>
    {WINDOW_OPTIONS.map(option => <button
      key={option}
      type="button"
      className={`window-option${value === option ? ' active' : ''}`}
      aria-pressed={value === option}
      data-testid={`window-${option}`}
      onClick={() => onChange(option)}
    >{labels[option]}</button>)}
  </div>;
}

/**
 * A coverage warning, rendered only when the data really is truncated.
 *
 * The distinction matters: a quiet gateway also has an empty window, and telling
 * its operator "your history was trimmed" would send them looking for a problem
 * that does not exist. The backend decides, using the retention cap; this simply
 * reports its verdict.
 */
export function CoverageNotice({ complete, rows, since }: {
  complete: boolean; rows: number; since: number;
}) {
  const { t, language } = usePreferences();
  if (complete) return null;
  const time = new Date(since).toLocaleString(language === 'zh' ? 'zh-CN' : 'en-US', {
    month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit',
  });
  return <p className="notice notice-warning" role="status" data-testid="coverage-warning">
    {t('insightsTruncated', { since: sanitize(time), rows })}
  </p>;
}
