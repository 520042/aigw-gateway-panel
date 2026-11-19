import { useState } from 'react';
import { useMutation } from '@tanstack/react-query';
import { RefreshCw, Trash2, UserCheck } from 'lucide-react';
import { api } from '../lib/api';
import { queryClient, queryKeys, useSources, useSubscriptions } from '../lib/queries';
import { formatDate, sanitize } from '../lib/format';
import { usePreferences } from '../components/Preferences';
import { describeErrorCode } from '../i18n/errors';
import {
  EmptyState, ErrorNotice, Field, Loading, PageHeading, RefreshButton, StatusBadge,
} from '../components/UI';
import type { SubscriptionPlatform } from '../lib/types';

type Platform = SubscriptionPlatform;
/**
 * Platforms that renew themselves, so the refresh action applies.
 *
 * Mirrors `platform_is_refreshable` on the backend: a preset connector renews
 * exactly like the generic OAuth2 one, and offering the button only for
 * `oauth2` used to hide renewal from accounts the backend would happily renew.
 */
const REFRESHABLE_PLATFORMS = new Set<Platform>(['oauth2', 'claude_code']);

export function SubscriptionsPage() {
  const { t, language } = usePreferences();
  const query = useSubscriptions();
  const sources = useSources();
  const [notice, setNotice] = useState<string | null>(null);
  const refresh = useMutation({
    mutationFn: async (id: string) => api.refreshSubscription(id),
    onSuccess: result => {
      setNotice(t(result.outcome === 'renewed' ? 'subscriptionRenewed' : result.outcome === 'already_fresh' ? 'subscriptionAlreadyFresh' : 'subscriptionNotRefreshable'));
      void queryClient.invalidateQueries({ queryKey: queryKeys.subscriptions });
    },
  });
  const remove = useMutation({
    mutationFn: async (id: string) => api.deleteSubscription(id),
    onSuccess: () => void queryClient.invalidateQueries({ queryKey: queryKeys.subscriptions }),
  });
  const link = useMutation({
    mutationFn: async ({ sourceId, accountId }: { sourceId: string; accountId: string | null }) =>
      api.linkSourceSubscription(sourceId, accountId),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.subscriptions });
      void queryClient.invalidateQueries({ queryKey: queryKeys.sources });
    },
  });


  return <div className="page stack"><PageHeading title={t('subscriptions')} description={t('accountsPageDesc')}>
    <RefreshButton refresh={() => { void query.refetch(); }} busy={query.isFetching} />
  </PageHeading>
    {/* The duties boundary, stated on the page itself: a credential is created by
        authorizing a platform, not by filling a form here. Without this line an
        operator reasonably expects to create one here, and then the page grows a
        second creation path again. */}
    <p className="hint" data-testid="accounts-duty-note">{t('accountsDutyNote')}</p>
    {notice && <div role="status" className="notice notice-success">{notice}</div>}
    {query.error && <ErrorNotice error={query.error} retry={() => { void query.refetch(); }} />}
    <section className="panel">{query.isPending ? <Loading /> : !query.data?.length ? <EmptyState title={t('noSubscriptions')} description={t('noSubscriptionsDesc')} /> : <div className="stack">{query.data.map(account => <article className="panel subscription-row" data-testid={`subscription-${account.id}`} key={account.id}>
      <div className="source-card-header"><span className="source-icon"><UserCheck size={19} /></span>
        <div className="source-identity"><h2>{sanitize(account.name)}</h2><code>{sanitize(account.platform)}</code></div>
        <div className="badges"><StatusBadge status={account.status} /></div>
      </div>
      <div className="source-meta">
        <span>{t('subscriptionExpires')}: {account.expires_at ? formatDate(account.expires_at, language, t('unknown')) : t('subscriptionNoExpiry')}</span>
        <span>{t('subscriptionLastRefresh')}: {account.last_refresh_at ? formatDate(account.last_refresh_at, language, t('unknown')) : t('subscriptionNeverRefreshed')}</span>
        <span>{t('subscriptionLinkedCount', { count: account.linked_sources })}</span>
      </div>
      {account.last_refresh_error && <p className="notice notice-error">{describeErrorCode(account.last_refresh_error, language) ?? sanitize(account.last_refresh_error)}</p>}
      <div className="source-actions"><div className="actions">
        {REFRESHABLE_PLATFORMS.has(account.platform) && <button className="button button-small" data-testid={`subscription-refresh-${account.id}`} onClick={() => refresh.mutate(account.id)} disabled={refresh.isPending}><RefreshCw size={14} />{t('subscriptionRefresh')}</button>}
        <button className="icon-button button-danger" aria-label={`${t('delete')} ${account.name}`} onClick={() => { if (window.confirm(t('subscriptionDeleteConfirm', { name: account.name }))) remove.mutate(account.id); }} disabled={remove.isPending}><Trash2 size={16} /></button>
      </div></div>
      <Field label={t('subscriptionLinkSource')}>
        <select data-testid={`subscription-link-${account.id}`} value={account.linked_source_ids[0] ?? ''} onChange={event => {
          const next = event.target.value;
          const previous = account.linked_source_ids[0];
          if (next === previous) return;
          // Unlinking targets the source that is CURRENTLY linked; linking a
          // different source replaces that source's own mapping (backend side).
          if (!next && previous) link.mutate({ sourceId: previous, accountId: null });
          else link.mutate({ sourceId: next, accountId: account.id });
        }} disabled={link.isPending || !sources.data?.length}>
          <option value="">{t('subscriptionLinkNone')}</option>
          {(sources.data ?? []).filter(source => !source.is_demo).map(source => <option key={source.id} value={source.id}>{source.name}</option>)}
        </select>
      </Field>
      {link.error && <ErrorNotice error={link.error} />}
      <p className="hint">{t('subscriptionLinkHint')}</p>
      {refresh.error && <ErrorNotice error={refresh.error} />}
      {remove.error && <ErrorNotice error={remove.error} />}
    </article>)}</div>}</section>
  </div>;
}
