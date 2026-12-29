import { AlertCircle, CheckCircle2, Inbox, LoaderCircle, RefreshCw } from 'lucide-react';
import type { ReactNode } from 'react';
import { ApiError } from '../lib/api';
import { sanitize } from '../lib/format';
import { describeErrorCode } from '../i18n/errors';
import { statusLabel } from '../i18n';
import { usePreferences } from './Preferences';

export function Badge({ children, tone = 'neutral' }: { children: ReactNode; tone?: 'neutral' | 'good' | 'warning' | 'bad' | 'accent' }) {
  return <span className={`badge badge-${tone}`}>{children}</span>;
}
export function StatusBadge({ status }: { status: string }) {
  const { t } = usePreferences();
  const good = /^(verified|reachable|ready|ok|success|healthy|enabled)$/.test(status);
  const bad = /^(error|auth_error|unreachable|failed|failure|unavailable)$/.test(status);
  return <Badge tone={good ? 'good' : bad ? 'bad' : 'neutral'}>{sanitize(statusLabel(status, t))}</Badge>;
}
export function ErrorNotice({ error, retry }: { error: unknown; retry?: () => void }) {
  const { t, language } = usePreferences();
  const apiError = error instanceof ApiError ? error : null;
  const detail = apiError ? describeErrorCode(apiError.code, language) ?? t(apiError.kind, { status: apiError.status }) : t('error');
  // A 403 is an answer, not a hiccup: the same token will be refused again, so a
  // retry button would only invite the operator to re-ask the same question. The
  // reason is still shown inline, next to the block that failed.
  const canRetry = Boolean(retry) && apiError?.status !== 403;
  return <div role="alert" className="notice notice-error"><AlertCircle size={17} /><div><strong>{detail}</strong>
    {apiError && <div className="error-meta"><code>{sanitize(apiError.code)}</code>{apiError.requestId && <span>{t('requestId')}: <code>{sanitize(apiError.requestId)}</code></span>}</div>}
  </div>{canRetry && <button className="button button-small" onClick={retry}>{t('retry')}</button>}</div>;
}
export function SuccessNotice({ children }: { children: ReactNode }) {
  return <div role="status" className="notice notice-success"><CheckCircle2 size={17} /><span>{children}</span></div>;
}
export function Loading() {
  const { t } = usePreferences();
  return <div role="status" className="loading"><LoaderCircle size={18} className="spin" />{t('loading')}</div>;
}
export function EmptyState({ title, description, children }: { title: string; description?: string; children?: ReactNode }) {
  return <div className="empty-state"><Inbox size={25} aria-hidden="true" /><h3>{title}</h3>{description && <p>{description}</p>}{children}</div>;
}
export function PageHeading({ title, description, children }: { title: string; description: string; children?: ReactNode }) {
  return <div className="page-heading"><div><h1>{title}</h1><p>{description}</p></div><div className="actions">{children}</div></div>;
}
export function RefreshButton({ refresh, busy }: { refresh: () => void; busy: boolean }) {
  const { t } = usePreferences();
  return <button className="button" disabled={busy} onClick={refresh}><RefreshCw size={15} className={busy ? 'spin' : ''} />{t('refresh')}</button>;
}
export function Field({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return <label className="field"><span>{label}</span>{children}{hint && <small>{hint}</small>}</label>;
}
