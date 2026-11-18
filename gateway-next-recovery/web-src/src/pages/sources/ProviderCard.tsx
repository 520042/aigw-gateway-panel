import { Badge } from '../../components/UI';
import { usePreferences } from '../../components/Preferences';
import { sanitize } from '../../lib/format';
import { GROUP_HINT, GROUP_LABEL, LOGIN_LABEL, PROVIDER_GROUPS, groupOf, loginIsDriven } from '../../lib/providers';
import { pluginText } from '../../lib/pluginFields';
import type { Provider } from '../../lib/types';

export interface ProviderCardProps {
  provider: Provider;
  /** Sources already created from this platform. */
  linkedSources: number;
  onLogin: () => void;
  onAdd: () => void;
}

/**
 * One platform in the catalogue.
 *
 * The button is decided by what the gateway can actually do with the platform,
 * not by whether a login button looks tidy:
 *
 *   one_click / qr / device / oauth -> a button that starts that flow
 *   manual                          -> "fill in the credential", which opens the
 *                                      normal form focused on the secret
 *   none                            -> no button, and the card says so
 *
 * Showing a login button for `manual` would promise a flow this build cannot
 * drive; hiding the platform entirely would be worse, because the operator can
 * still add it by pasting a credential.
 */
export function ProviderCard({ provider, linkedSources, onLogin, onAdd }: ProviderCardProps) {
  const { t, language } = usePreferences();
  const driven = loginIsDriven(provider.login);
  const name = pluginText(provider.name, language, provider.id);
  const note = provider.note ? pluginText(provider.note, language) : '';
  return <article className="panel provider-card" data-testid={`provider-${provider.id}`}>
    <div className="provider-head">
      <div className="provider-identity">
        <h3>{name}</h3>
        <code>{sanitize(provider.id)}</code>
      </div>
      <div className="badges">
        <Badge tone={provider.login === 'none' ? 'neutral' : driven ? 'good' : 'warning'}>
          {t(LOGIN_LABEL[provider.login])}
        </Badge>
        {linkedSources > 0 && <Badge tone="accent">{t('providerLinkedCount', { count: linkedSources })}</Badge>}
      </div>
    </div>
    <p className="hint provider-url">{sanitize(provider.base_url)}</p>
    {note && <p className="hint">{note}</p>}
    {provider.models && provider.models.length > 0 && <p className="hint">
      {t('providerModelCount', { count: provider.models.length })}
      {' · '}
      <code>{sanitize(provider.models.slice(0, 3).join(', '))}</code>
      {provider.models.length > 3 && ' …'}
    </p>}
    <div className="actions">
      {provider.login === 'none'
        // Nothing to obtain: say so rather than showing a disabled button.
        ? <span className="hint" data-testid={`provider-nocred-${provider.id}`}>{t('providerNoCredential')}</span>
        : driven
          ? <button className="button button-small button-primary" data-testid={`provider-login-${provider.id}`} onClick={onLogin}>
            {t(LOGIN_LABEL[provider.login])}
          </button>
          : <button className="button button-small" data-testid={`provider-add-${provider.id}`} onClick={onAdd}>
            {t('providerPasteCredential')}
          </button>}
      {driven && <button className="button button-small" data-testid={`provider-manual-${provider.id}`} onClick={onAdd}>{t('providerAddManually')}</button>}
    </div>
  </article>;
}

/** Group heading with its own disclosure state, owned by the page. */
export function ProviderGroupHeader({ group, count, open, onToggle }: {
  group: typeof PROVIDER_GROUPS[number]; count: number; open: boolean; onToggle: () => void;
}) {
  const { t } = usePreferences();
  return <button type="button" className="category-toggle" aria-expanded={open} onClick={onToggle}>
    <span className={open ? 'category-chevron open' : 'category-chevron'} aria-hidden="true">▸</span>
    <h2>{t(GROUP_LABEL[group])}</h2>
    <Badge tone="neutral">{t('providerCategoryCount', { count })}</Badge>
    <span className="hint category-hint">{t(GROUP_HINT[group])}</span>
  </button>;
}

export { groupOf };
