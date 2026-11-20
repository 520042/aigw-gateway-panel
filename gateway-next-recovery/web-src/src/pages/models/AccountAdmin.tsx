import { useState } from 'react';
import { useMutation } from '@tanstack/react-query';
import { RefreshCw, Trash2, UserCheck } from 'lucide-react';
import { api } from '../../lib/api';
import { queryClient, queryKeys, useSources, useSubscriptions } from '../../lib/queries';
import { formatDate, sanitize } from '../../lib/format';
import { usePreferences } from '../../components/Preferences';
import { describeErrorCode } from '../../i18n/errors';
import { Badge, EmptyState, ErrorNotice, Loading, StatusBadge } from '../../components/UI';
import { Collapse } from '../../components/Collapse';
import type { SubscriptionPlatform } from '../../lib/types';

type Platform = SubscriptionPlatform;
/**
 * Platforms that renew themselves, so the refresh action applies.
 *
 * Mirrors `platform_is_refreshable` on the backend: a preset connector renews
 * exactly like the generic OAuth2 one, and offering the button only for
 * `oauth2` used to hide renewal from accounts the backend would happily renew.
 */
const REFRESHABLE_PLATFORMS = new Set<Platform>(['oauth2', 'claude_code']);

/**
 * The accounts behind the sources: renewal, expiry, and which source draws on
 * which account.
 *
 * Folded by default. This used to be a whole page, and its empty state said "this
 * page only manages existing credentials" — accurate, and a sign the page had no
 * reason to exist on its own. It is maintenance, so it lives under the models it
 * feeds, one click away.
 */
export function AccountAdmin() {
  const { t, language } = usePreferences();
  const query = useSubscriptions();
  const sources = useSources();
  const [open, setOpen] = useState(false);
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
    mutationFn: async (input: { sourceId: string; accountIds: string[] }) => api.linkSourceSubscription(input.sourceId, input.accountIds),
    onSuccess: () => { void queryClient.invalidateQueries({ queryKey: queryKeys.subscriptions }); void queryClient.invalidateQueries({ queryKey: queryKeys.sources }); },
  });
  /** Accounts already backing `sourceId`, excluding `except`. */
  function otherAccountsOnSource(except: string, sourceId: string): string[] {
    return (query.data ?? [])
      .filter(account => account.id !== except && account.linked_source_ids.includes(sourceId))
      .map(account => account.id);
  }

  return <section className="panel" data-testid="account-admin">
    <div className="section-heading">
      <button type="button" className="category-toggle" aria-expanded={open} onClick={() => setOpen(value => !value)}
        data-testid="account-admin-toggle">
        <span className={open ? 'category-chevron open' : 'category-chevron'} aria-hidden="true">▸</span>
        <h2><UserCheck size={18} />{t('accountAdminTitle')}</h2>
        <Badge tone="neutral">{query.data?.length ?? 0}</Badge>
      </button>
      {!open && <span className="hint">{t('accountAdminFolded')}</span>}
    </div>
    <Collapse open={open} testId="account-admin-body">
      <p className="hint">{t('accountsDutyNote')}</p>
      {notice && <div role="status" className="notice notice-success">{notice}</div>}
      {query.error && <ErrorNotice error={query.error} retry={() => { void query.refetch(); }} />}
      {query.isPending ? <Loading />
        : !query.data?.length ? <EmptyState title={t('noSubscriptions')} description={t('noSubscriptionsDesc')} />
          : <div className="stack">{query.data.map(account => <article className="panel subscription-row" data-testid={`subscription-${account.id}`} key={account.id}>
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
            {/* Linking is per source, not per account: a source draws from a pool,
                and the order in that pool is which account is tried first. */}
            <div className="pool-links" data-testid={`subscription-pools-${account.id}`}>
              <span className="hint">{t('subscriptionLinkSource')}</span>
              {(sources.data ?? []).filter(source => !source.is_demo).map(source => {
                const linked = account.linked_source_ids.includes(source.id);
                return <label key={source.id} className="check-label">
                  <input type="checkbox" checked={linked}
                    data-testid={`subscription-link-${account.id}-${source.id}`}
                    disabled={link.isPending}
                    onChange={() => {
                      // The backend replaces the pool with what is sent, so the
                      // existing members have to travel with the change.
                      const others = otherAccountsOnSource(account.id, source.id);
                      link.mutate({ sourceId: source.id, accountIds: linked ? others : [...others, account.id] });
                    }} />
                  <span>{source.name}</span>
                </label>;
              })}
              {!sources.data?.length && <span className="hint">{t('subscriptionLinkNoSources')}</span>}
            </div>
            {link.error && <ErrorNotice error={link.error} />}
            <p className="hint">{t('subscriptionLinkHint')}</p>
            {refresh.error && <ErrorNotice error={refresh.error} />}
            {remove.error && <ErrorNotice error={remove.error} />}
          </article>)}</div>}
    </Collapse>
  </section>;
}
