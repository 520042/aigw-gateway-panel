import { useState, type FormEvent } from 'react';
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
import type { SubscriptionInput, SubscriptionPlatform } from '../lib/types';
import { AuthorizationPanel } from './subscriptions/AuthorizationPanel';
import { PlatformLoginPanel } from './subscriptions/PlatformLoginPanel';

type Platform = SubscriptionPlatform;
/**
 * Platforms that renew themselves, so the refresh action applies.
 *
 * Mirrors `platform_is_refreshable` on the backend: a preset connector renews
 * exactly like the generic OAuth2 one, and offering the button only for
 * `oauth2` used to hide renewal from accounts the backend would happily renew.
 */
const REFRESHABLE_PLATFORMS = new Set<Platform>(['oauth2', 'claude_code']);
/** Platforms the create form can produce; preset connectors use the flow below. */
type CreatablePlatform = 'oauth2' | 'static_token';
/** What the create form holds before it becomes an API input. */
interface DraftForm {
  name: string;
  platform: CreatablePlatform;
  token_endpoint: string;
  client_id: string;
  client_secret: string;
  refresh_token: string;
  allow_private: boolean;
  static_token: string;
}

const emptyDraft: DraftForm = {
  name: '', platform: 'oauth2', token_endpoint: '', client_id: '', client_secret: '',
  refresh_token: '', allow_private: false, static_token: '',
};

export function SubscriptionsPage() {
  const { t, language } = usePreferences();
  const query = useSubscriptions();
  const sources = useSources();
  const [draft, setDraft] = useState<DraftForm>(emptyDraft);
  const [notice, setNotice] = useState<string | null>(null);
  const create = useMutation({
    mutationFn: async (input: SubscriptionInput) => api.createSubscription(input),
    onSuccess: () => {
      setDraft(emptyDraft);
      void queryClient.invalidateQueries({ queryKey: queryKeys.subscriptions });
    },
  });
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

  function submit(event: FormEvent) {
    event.preventDefault();
    const input: SubscriptionInput = draft.platform === 'oauth2'
      ? {
          platform: 'oauth2', name: draft.name.trim(), allow_private: draft.allow_private,
          credential: {
            kind: 'oauth2', token_endpoint: draft.token_endpoint.trim(), client_id: draft.client_id.trim(),
            refresh_token: draft.refresh_token.trim(),
            ...(draft.client_secret.trim() ? { client_secret: draft.client_secret.trim() } : {}),
          },
        }
      : {
          platform: 'static_token', name: draft.name.trim(), allow_private: false,
          credential: { kind: 'static_token', token: draft.static_token.trim() },
        };
    if (!create.isPending) create.mutate(input);
  }

  return <div className="page stack"><PageHeading title={t('accountsPageTitle')} description={t('accountsPageDesc')}>
    <RefreshButton refresh={() => { void query.refetch(); }} busy={query.isFetching} />
  </PageHeading>
    {/* The duties boundary, stated on the page itself: a credential is created by
        authorizing a platform, not by filling a form here. Without this line an
        operator reasonably expects to create one here, and then the page grows a
        second creation path again. */}
    <p className="hint" data-testid="accounts-duty-note">{t('accountsDutyNote')}</p>
    <p className="notice notice-warning">{t('subscriptionPlatformNotice')}</p>
    <section className="panel"><h2><UserCheck size={18} />{t('subscriptionCreate')}</h2>
      <form className="stack" onSubmit={submit}>
        <div className="runtime-grid">
          <Field label={t('subscriptionName')}>
            <input data-testid="subscription-name" value={draft.name} onChange={event => setDraft({ ...draft, name: event.target.value })} placeholder={t('subscriptionNamePlaceholder')} required maxLength={120} disabled={create.isPending} />
          </Field>
          <Field label={t('subscriptionPlatform')}>
            <select data-testid="subscription-platform" value={draft.platform} onChange={event => setDraft({ ...draft, platform: event.target.value as CreatablePlatform })} disabled={create.isPending}>
              <option value="oauth2">{t('subscriptionPlatformOauth')}</option>
              <option value="static_token">{t('subscriptionPlatformStatic')}</option>
            </select>
          </Field>
        </div>
        {draft.platform === 'oauth2' ? <>
          <div className="runtime-grid">
            <Field label={t('subscriptionTokenEndpoint')} hint={t('subscriptionTokenEndpointHint')}>
              <input data-testid="subscription-token-endpoint" type="url" value={draft.token_endpoint} onChange={event => setDraft({ ...draft, token_endpoint: event.target.value })} placeholder="https://auth.example.com/oauth/token" required disabled={create.isPending} />
            </Field>
            <Field label={t('subscriptionClientId')}>
              <input data-testid="subscription-client-id" value={draft.client_id} onChange={event => setDraft({ ...draft, client_id: event.target.value })} required maxLength={256} disabled={create.isPending} />
            </Field>
          </div>
          <div className="runtime-grid">
            <Field label={t('subscriptionClientSecret')} hint={t('subscriptionSecretHint')}>
              <input data-testid="subscription-client-secret" type="password" value={draft.client_secret} onChange={event => setDraft({ ...draft, client_secret: event.target.value })} autoComplete="new-password" disabled={create.isPending} />
            </Field>
            <Field label={t('subscriptionRefreshCredential')} hint={t('subscriptionRefreshCredentialHint')}>
              <input data-testid="subscription-refresh-credential" type="password" value={draft.refresh_token} onChange={event => setDraft({ ...draft, refresh_token: event.target.value })} autoComplete="new-password" required disabled={create.isPending} />
            </Field>
          </div>
          <label className="check-label"><input data-testid="subscription-allow-private" type="checkbox" checked={draft.allow_private} onChange={event => setDraft({ ...draft, allow_private: event.target.checked })} />{t('subscriptionAllowPrivate')}</label>
        </> : <Field label={t('subscriptionStaticCredential')} hint={t('subscriptionStaticCredentialHint')}>
          <input data-testid="subscription-static-credential" type="password" value={draft.static_token} onChange={event => setDraft({ ...draft, static_token: event.target.value })} autoComplete="new-password" required disabled={create.isPending} />
        </Field>}
        <button data-testid="subscription-create" className="button button-primary" disabled={create.isPending || !draft.name.trim()}>{t('subscriptionCreateAction')}</button>
      </form>
      {create.error && <ErrorNotice error={create.error} />}
    </section>
    <PlatformLoginPanel onAuthorized={() => { void query.refetch(); }} />
    <AuthorizationPanel />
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
