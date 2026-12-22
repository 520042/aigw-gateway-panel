import { usePreferences } from '../../components/Preferences';
import { statusLabel } from '../../i18n';
import { milliseconds, sanitize } from '../../lib/format';
import type { ProgressSnapshot } from '../../lib/progressStream';

export interface LiveSource {
  id: string;
  name: string;
}

/**
 * The "Live" panel above the request table: what is running right now and what
 * finished in the last few moments. Everything here comes from the SSE stream's
 * latest snapshot — the panel keeps no history of its own, so a reconnect or a
 * page reload simply picks up from the gateway's current state.
 */
export function LiveRequests({
  snapshot,
  sources,
  now,
}: {
  snapshot: ProgressSnapshot | null;
  sources: LiveSource[];
  /** Test hook: "now" in epoch ms, so relative times are deterministic. */
  now?: number;
}) {
  const { t } = usePreferences();
  const sourceName = (id: string | undefined) =>
    id ? sources.find(source => source.id === id)?.name ?? id : '';
  const live = snapshot?.live ?? [];
  const recent = snapshot?.recent ?? [];
  const clock = now ?? Date.now();
  return <section className="live-requests" data-testid="live-requests" aria-live="polite">
    <div className="live-head">
      <strong>{t('liveTitle')}</strong>
      <span className="live-count" data-testid="live-count">{t('liveRunning', { count: snapshot?.live_count ?? live.length })}</span>
      {snapshot && <span className="hint" data-testid="live-totals">
        {t('liveTotals', { total: snapshot.requests_total, failed: snapshot.requests_failed })}
      </span>}
    </div>
    {live.length > 0 && <ul className="live-list" data-testid="live-list">
      {live.map(request => <li key={request.id}>
        <span className="live-dot" aria-hidden="true" />
        <span className="mono">{sanitize(request.model || t('liveRouting'))}</span>
        {request.source_id && <span className="hint">{sanitize(sourceName(request.source_id))}</span>}
        <span className="hint live-elapsed">{milliseconds(request.elapsed_ms, t('unknown'))}</span>
      </li>)}
      {snapshot && snapshot.live_count > live.length && <li className="hint">
        {t('liveMoreRunning', { hidden: snapshot.live_count - live.length })}
      </li>}
    </ul>}
    {recent.length > 0 && <ul className="live-list live-recent" data-testid="live-recent">
      {recent.map(request => <li key={request.id} className={`live-recent-item status-${request.status}`}>
        <span className={`live-status live-status-${request.status}`}>{sanitize(statusLabel(request.status, t))}</span>
        <span className="mono">{sanitize(request.model)}</span>
        {request.source_id && <span className="hint">{sanitize(sourceName(request.source_id))}</span>}
        <span className="hint">{milliseconds(request.duration_ms, t('unknown'))}</span>
        <span className="hint live-ago">{t('liveAgo', { seconds: Math.max(0, Math.round((clock - request.finished_at) / 1000)) })}</span>
        {request.error_code && <code className="hint">{sanitize(request.error_code)}</code>}
      </li>)}
    </ul>}
    {snapshot && live.length === 0 && recent.length === 0 && <p className="hint" data-testid="live-empty">{t('liveEmpty')}</p>}
  </section>;
}
