import { useState, type FormEvent } from 'react';
import { useMutation } from '@tanstack/react-query';
import { UserCheck } from 'lucide-react';
import { api } from '../../lib/api';
import { queryClient, queryKeys } from '../../lib/queries';
import { usePreferences } from '../../components/Preferences';
import { ErrorNotice, Field } from '../../components/UI';
import { Collapse } from '../../components/Collapse';
import type { SubscriptionInput } from '../../lib/types';
import { AuthorizationPanel } from '../subscriptions/AuthorizationPanel';
import { PlatformLoginPanel } from '../subscriptions/PlatformLoginPanel';

type CreatablePlatform = 'oauth2' | 'static_token';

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

/**
 * Every way a credential can be obtained, in one place.
 *
 * This used to live on the accounts page, which made that page both a creation
 * surface and a ledger — two jobs in one place, and the operator's objection was
 * that it duplicated the sources page. All three entry points moved here:
 *
 *   1. a catalogue platform's own login (device / QR / redirect), driven from the
 *      platform card
 *   2. a generic OAuth2 or static-credential account, for a provider the
 *      catalogue does not list
 *   3. a preset connector authorization
 *
 * The accounts page keeps none of them: it manages credentials that already
 * exist. That split is the whole point — one place creates, one place governs.
 */
export function GrantPanel() {
  const { t } = usePreferences();
  const [draft, setDraft] = useState<DraftForm>(emptyDraft);
  // Folded by default: signing in a new account is something an operator does
  // occasionally, while reading the page is what they do every visit. Left open,
  // its three forms filled the whole screen and pushed the actual source list out
  // of sight.
  const [open, setOpen] = useState(false);
  const create = useMutation({
    mutationFn: async (input: SubscriptionInput) => api.createSubscription(input),
    onSuccess: () => {
      setDraft(emptyDraft);
      void queryClient.invalidateQueries({ queryKey: queryKeys.subscriptions });
    },
  });

  function submit(event: FormEvent) {
    event.preventDefault();
    if (create.isPending || !draft.name.trim()) return;
    // One shape, two providers: the generic OAuth2 needs an endpoint, client id
    // and refresh token; the static one needs only a token. Sending the unused
    // half would make the backend reject a form that looked complete.
    const credential: SubscriptionInput['credential'] = draft.platform === 'oauth2'
      ? {
        kind: 'oauth2',
        token_endpoint: draft.token_endpoint.trim(),
        client_id: draft.client_id.trim(),
        client_secret: draft.client_secret.trim() || null,
        refresh_token: draft.refresh_token.trim(),
      }
      : { kind: 'static_token', token: draft.static_token.trim() };
    create.mutate({ name: draft.name.trim(), platform: draft.platform, allow_private: draft.allow_private, credential });
  }

  return <section className="panel stack" data-testid="grant-panel">
    <div className="section-heading">
      <button type="button" className="category-toggle" aria-expanded={open} onClick={() => setOpen(value => !value)} data-testid="grant-toggle">
        <span className={open ? 'category-chevron open' : 'category-chevron'} aria-hidden="true">▸</span>
        <h2><UserCheck size={18} />{t('grantPanelTitle')}</h2>
        {!open && <span className="hint">{t('grantPanelFolded')}</span>}
      </button>
      {open && <span className="hint">{t('grantPanelHint')}</span>}
    </div>
    <Collapse open={open} testId="grant-body">
    <p className="notice notice-warning">{t('subscriptionPlatformNotice')}</p>

    {/* A catalogue platform logs in from its own card. This section is for a
        provider the catalogue does not list, which is why it asks for endpoints
        rather than offering a platform picker. */}
    <form className="stack" onSubmit={submit} data-testid="grant-form">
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

      <PlatformLoginPanel onAuthorized={() => { void queryClient.invalidateQueries({ queryKey: queryKeys.subscriptions }); }} />
      <AuthorizationPanel />
    </Collapse>
  </section>;
}
