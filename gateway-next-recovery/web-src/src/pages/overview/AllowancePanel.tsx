import { Clock } from 'lucide-react';
import type { AllowanceHour, AllowanceOutlook, AllowanceOutlookConnection } from '../../lib/types';
import { usePreferences } from '../../components/Preferences';
import { Badge, EmptyState, ErrorNotice, Loading } from '../../components/UI';
import { sanitize } from '../../lib/format';
import { relativeTime } from '../models/GroupRow';

/**
 * The allowance trend and what is about to lapse.
 *
 * Two questions this answers that nothing else in the console could:
 *
 *   * "is this allowance actually going down" — the sparkline, from the hourly
 *     history the background reader records;
 *   * "will it expire with most of it unspent" — the warning badge, which is the
 *     whole reason the trend is kept.
 *
 * A warning is advisory. It never changes routing: an account is drained by
 * traffic, not by a console deciding to spend it.
 */
export function AllowancePanel({ data, error, pending, onRetry }: {
  data: AllowanceOutlook | undefined;
  error: unknown;
  pending: boolean;
  onRetry: () => void;
}) {
  const { t } = usePreferences();
  if (error) return <section className="panel" data-testid="allowance-panel">
    <SectionHeading count={null} />
    <ErrorNotice error={error} retry={onRetry} />
  </section>;
  if (!data && pending) return <section className="panel" data-testid="allowance-panel">
    <SectionHeading count={null} />
    <Loading />
  </section>;

  const rows = data?.connections ?? [];
  const warned = rows.filter(row => row.warning);
  // The two empty states must never look alike: "everyone is fine" and "nothing
  // here can be read" are different facts, and the second one means the panel is
  // not watching anything at all.
  const readable = rows.filter(row => row.known);
  // Only claim "nothing expiring" when something was actually read. A panel that
  // cannot see any allowance reporting a healthy verdict is the worst of both:
  // it looks like monitoring and is monitoring nothing.
  const verdict = readable.length ? warned.length : null;
  return <section className="panel" data-testid="allowance-panel">
    <SectionHeading count={verdict} />
    {!rows.length
      ? <EmptyState title={t('allowanceEmptyTitle')} description={t('allowanceEmptyDesc')} />
      : !readable.length
        ? <EmptyState title={t('allowanceNoReaderTitle')} description={t('allowanceNoReader')} />
        : <>
          <div className="allowance-list" role="list">
            {rows.map(row => <AllowanceRow key={row.connection_id} row={row} />)}
          </div>
          <p className="hint" data-testid="allowance-history-note">{t('allowanceHistoryFromNow')}</p>
        </>}
  </section>;
}

function SectionHeading({ count }: { count: number | null }) {
  const { t } = usePreferences();
  return <div className="section-heading section-heading-tight">
    <div>
      <h2><Clock size={18} />{t('allowancePanelTitle')}
        {count != null && count > 0 && <Badge tone="warning">{t('allowanceNeedsAttention', { count })}</Badge>}
        {count === 0 && <Badge tone="good">{t('allowanceHealthy')}</Badge>}
      </h2>
      <p className="hint">{t('allowancePanelHint')}</p>
    </div>
  </div>;
}

function AllowanceRow({ row }: { row: AllowanceOutlookConnection }) {
  const { t, language } = usePreferences();
  const left = row.left_share;
  return <div className="allowance-row" role="listitem" data-testid={`allowance-${row.connection_id}`}>
    <div className="allowance-identity">
      <strong>{sanitize(row.display_name)}</strong>
      <span className="hint">
        {row.known && left != null
          ? t('allowanceLeft', { percent: Math.round(left * 100) })
          : t('allowanceUnknown')}
      </span>
    </div>
    <Sparkline history={row.history} label={t('allowanceTrendAria', { name: row.display_name })} />
    <div className="allowance-state">
      {row.warning === 'unused_before_expiry' && <Badge tone="bad">
        {t('allowanceUnusedBeforeExpiry', { when: expiryLabel(row, language) })}
      </Badge>}
      {row.warning === 'expiring_soon' && <Badge tone="warning">
        {t('allowanceExpiringSoon', { when: expiryLabel(row, language) })}
      </Badge>}
      {!row.warning && row.expires_at == null && row.known && row.hours_to_expiry == null
        && <span className="hint">{t('allowanceNoExpiry')}</span>}
      {!row.warning && row.expires_at != null && <span className="hint">
        {t('planExpires', { when: relativeTime(row.expires_at, language) })}
      </span>}
      {row.burn && <span className="hint" data-testid={`allowance-burn-${row.connection_id}`}>
        {t('allowanceBurnEstimate', {
          hours: Math.max(1, Math.round(row.burn.hours_left)),
          samples: row.burn.samples,
        })}
      </span>}
      {!row.burn && row.known && !row.spent && <span className="hint">{t('allowanceNoEstimate')}</span>}
    </div>
  </div>;
}

/** "3d" / "6h", from the same relative-time helper the plan uses.
 *
 * The bare duration, not `planExpires`: the badge templates already say what is
 * happening to the deadline, and wrapping it produced "3d 到期到期". */
function expiryLabel(row: AllowanceOutlookConnection, language: 'zh' | 'en'): string {
  if (row.expires_at == null) return '—';
  return relativeTime(row.expires_at, language);
}

/** Width and height of the trend line. Small on purpose: it is a shape, not a chart. */
const SPARK_W = 72;
const SPARK_H = 20;

/**
 * A trend line over the retained hours.
 *
 * Points without a share are skipped rather than plotted as zero — the gap is a
 * failed read, and drawing it at the bottom would invent a cliff. Fewer than two
 * plottable points draws nothing: a single dot is not a trend and would be read
 * as a flat line.
 */
function Sparkline({ history, label }: { history: AllowanceHour[]; label: string }) {
  const points = history.filter(point => point.left_share != null);
  if (points.length < 2) return <span className="allowance-spark" aria-hidden="true" />;
  const first = points[0].hour;
  const span = Math.max(1, points[points.length - 1].hour - first);
  const path = points
    .map((point, index) => {
      const x = ((point.hour - first) / span) * (SPARK_W - 2) + 1;
      // 1 = full, 0 = empty; SVG y grows downward.
      const y = (1 - (point.left_share ?? 0)) * (SPARK_H - 2) + 1;
      return `${index === 0 ? 'M' : 'L'}${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(' ');
  return <svg className="allowance-spark" viewBox={`0 0 ${SPARK_W} ${SPARK_H}`} role="img" aria-label={label}>
    <path d={path} fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinejoin="round" strokeLinecap="round" />
  </svg>;
}
