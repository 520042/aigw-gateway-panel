import { useMemo, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { KeyRound, RefreshCw } from 'lucide-react';
import { api } from '../../lib/api';
import type {
  InstalledPackage,
  Provider,
  ProviderConnection,
  SubscriptionAccount,
} from '../../lib/types';
import { runtimeLoginEntries, type RuntimePrompt, type RuntimeProvider } from '../../lib/providers';
import { usePreferences } from '../../components/Preferences';
import { ErrorNotice, Loading } from '../../components/UI';
import { relativeTime } from '../models/GroupRow';
import { LoginDrawer } from './LoginDrawer';
import { PackageLoginDrawer } from './PackageLoginDrawer';
import { PackageKeyForm } from './PackageKeyForm';

interface PackageLoginTarget {
  packageId: string;
  providerId: string;
  providerName: string;
  methodIndex: number;
  methodType: 'api' | 'oauth';
  methodLabel: string;
  prompts: RuntimePrompt[];
}

interface PackageEntry {
  runtimeId: string;
  runtimeName?: string;
  label: string;
  type: 'api' | 'oauth';
  methodIndex?: number;
  prompts: RuntimePrompt[];
}

/** The account half of a connection, rendered inside its card's disclosure. */
export function ConnectionAccountPanel({
  connection,
  account,
  packages,
  catalogue,
  onChanged,
}: {
  connection: ProviderConnection;
  account?: SubscriptionAccount;
  packages: InstalledPackage[];
  catalogue: Provider[];
  onChanged: () => void;
}) {
  const { t, language } = usePreferences();
  const client = useQueryClient();
  const [keyValue, setKeyValue] = useState('');
  const [keyNotice, setKeyNotice] = useState<string | null>(null);
  const [inlineKey, setInlineKey] = useState<PackageEntry | null>(null);
  const [packageLogin, setPackageLogin] = useState<PackageLoginTarget | null>(null);
  const [firstPartyLogin, setFirstPartyLogin] = useState<{ provider: Provider; method?: string } | null>(null);

  const installed = useMemo(() => packages.find(pkg =>
    pkg.package === connection.package_name && pkg.version === connection.package_version)
    ?? packages.find(pkg => pkg.package === connection.package_name),
  [packages, connection.package_name, connection.package_version]);
  const detail = useQuery({
    queryKey: ['market-package-detail', installed?.id],
    queryFn: () => api.marketPackageDetail(installed!.id),
    enabled: !!installed && connection.implementation_kind === 'package',
    retry: false,
  });

  const entry = catalogue.find(provider => provider.id === connection.provider_id);
  const runtime = detail.data?.providers_runtime as RuntimeProvider[] | undefined;
  const runtimeEntries = useMemo(
    () => (runtime?.length ? runtimeLoginEntries(runtime, catalogue) : []),
    [runtime, catalogue],
  );
  // A package can serve more than one provider; only the methods that belong to
  // this connection's provider are offered here. When the runtime enumeration
  // comes back empty (Doubao Work's factory needs a desktop-app lookup that the
  // enumerator must not run), the package's statically scanned methods are used.
  const runtimePackageEntries = runtimeEntries.filter(candidate =>
    candidate.runtimeId === connection.provider_id || candidate.provider?.id === connection.provider_id);
  const staticMethods = (detail.data?.auth_methods ?? []) as {
    type: string; label: string; provider_id?: string;
  }[];
  const staticPackageEntries = staticMethods
    .filter(method => (method.type === 'oauth' || method.type === 'api')
      && (!method.provider_id || method.provider_id === connection.provider_id))
    .map((method, methodIndex) => ({
      runtimeId: method.provider_id ?? connection.provider_id,
      runtimeName: entry?.name.default,
      label: method.label,
      type: method.type as 'api' | 'oauth',
      methodIndex,
      prompts: [] as RuntimePrompt[],
    }));
  const packageEntries = runtimePackageEntries.length
    ? runtimePackageEntries.map(candidate => ({
      runtimeId: candidate.runtimeId,
      runtimeName: candidate.runtimeName,
      label: candidate.runtimeMethod?.label
        ?? (candidate.method.kind === 'oauth' ? t('loginMethodOauth') : t('loginMethodManual')),
      type: (candidate.runtimeMethod?.type ?? (candidate.method.kind === 'oauth' ? 'oauth' : 'api')) as 'api' | 'oauth',
      methodIndex: candidate.methodIndex,
      prompts: candidate.runtimeMethod?.prompts ?? [],
    })).filter(candidate => candidate.methodIndex != null)
    : staticPackageEntries;
  const firstPartyMethods = (entry?.methods ?? []).filter(method =>
    method.available && method.kind !== 'manual' && method.kind !== 'none');

  const saveKey = useMutation({
    mutationFn: () => api.updateProviderConnection(connection.id, {
      secret: keyValue.trim(),
      auth_kind: connection.auth_kind === 'none' ? 'api_key' : connection.auth_kind,
    }),
    onSuccess: () => {
      setKeyValue('');
      setKeyNotice(t('providerKeySaved'));
      void client.invalidateQueries({ queryKey: ['connection-models'] });
      onChanged();
    },
  });
  const refreshAccount = useMutation({
    mutationFn: () => api.refreshSubscription(account!.id),
    onSuccess: result => {
      setKeyNotice(t(result.outcome === 'renewed' ? 'providerAccountRenewed' : 'providerAccountFresh'));
      onChanged();
    },
  });
  const bound = !!connection.credential_ref && !!account;
  const canPasteKey = !connection.credential_ref && connection.auth_kind !== 'oauth' && connection.auth_kind !== 'device';

  function submitPackageMethod(candidate: PackageEntry) {
    if (!installed || candidate.methodIndex == null) return;
    if (candidate.type === 'api') {
      // An API key method needs no flow window: ask for the key in place.
      setInlineKey(candidate);
      return;
    }
    setPackageLogin({
      packageId: installed.id,
      providerId: candidate.runtimeId,
      providerName: candidate.runtimeName ?? entry?.name.default ?? connection.provider_id,
      methodIndex: candidate.methodIndex,
      methodType: candidate.type,
      methodLabel: candidate.label,
      prompts: candidate.prompts,
    });
  }

  return <>
    <div className="stack" data-testid={`connection-account-panel-${connection.id}`}>
      <p className="hint">{bound ? t('providerAccountBoundHint') : t('providerAccountHint')}</p>
      {bound && <div className="provider-account-card">
        <div>
          <strong>{account.name}</strong>
          <p className="hint">
            {account.status === 'active' ? t('providerAccountActive') : account.status === 'expired' ? t('providerAccountExpired') : account.status === 'unknown' ? t('providerAccountUnknown') : account.status}
            {account.expires_at != null && <> · {t('providerAccountExpires', { when: relativeTime(account.expires_at, language) })}</>}
          </p>
        </div>
        <button type="button" className="button button-small" disabled={refreshAccount.isPending}
          onClick={() => refreshAccount.mutate()} data-testid={`connection-account-refresh-${connection.id}`}>
          <RefreshCw size={13} />{refreshAccount.isPending ? t('working') : t('providerAccountRefresh')}
        </button>
      </div>}
      {refreshAccount.error && <ErrorNotice error={refreshAccount.error} />}
      {keyNotice && <p className="hint" role="status">{keyNotice}</p>}
      {detail.error && <ErrorNotice error={detail.error} retry={() => { void detail.refetch(); }} />}

      <div className="stack">
        <h3>{bound ? t('providerAddAnotherAccount') : t('providerSignIn')}</h3>
        {packageEntries.length > 0 && <div className="login-methods">
          {packageEntries.map((candidate, i) => {
            if (!installed || candidate.methodIndex == null) return null;
            return <button key={`${candidate.runtimeId}:${i}`} type="button" className="button login-method-choice"
              data-testid={`connection-signin-${connection.id}-${i}`}
              onClick={() => submitPackageMethod(candidate)}>
              <KeyRound size={13} />
              <span>{candidate.label}</span>
              <span className="hint">{t(candidate.type === 'oauth' ? 'loginMethodOauth' : 'loginMethodManual')}</span>
            </button>;
          })}
        </div>}
        {!packageEntries.length && firstPartyMethods.length > 0 && <div className="login-methods">
          {firstPartyMethods.map(method => <button key={method.id} type="button" className="button login-method-choice"
            data-testid={`connection-signin-${connection.id}-${method.id}`}
            onClick={() => setFirstPartyLogin({ provider: entry!, method: method.id })}>
            <KeyRound size={13} />
            <span>{method.label?.translations?.[language === 'zh' ? 'zh-CN' : 'en'] ?? method.label?.default ?? t('loginMethodDevice')}</span>
            <span className="hint">{t(method.kind === 'oauth' ? 'loginMethodOauth' : 'loginMethodDevice')}</span>
          </button>)}
        </div>}
        {!packageEntries.length && !firstPartyMethods.length && !detail.error && (
          connection.implementation_kind === 'package' && detail.isPending
            ? <Loading />
            : <p className="hint" data-testid={`connection-no-method-${connection.id}`}>
              {connection.implementation_kind === 'package'
                ? t('providerNoPackageMethod')
                : t('providerNoMethod')}
            </p>)}

        {inlineKey && installed && inlineKey.methodIndex != null && <PackageKeyForm
          packageId={installed.id}
          providerId={inlineKey.runtimeId}
          connectionId={connection.id}
          methodIndex={inlineKey.methodIndex}
          label={inlineKey.label}
          prompts={inlineKey.prompts}
          onCancel={() => setInlineKey(null)}
          onSaved={saved => {
            setInlineKey(null);
            const boundHere = saved.connection_sync?.connections.some(entry =>
              entry.connection_id === connection.id && entry.status === 'bound');
            setKeyNotice(t(boundHere ? 'providerKeySaved' : 'loginBindingFailed'));
            void client.invalidateQueries({ queryKey: ['connection-models'] });
            void client.invalidateQueries({ queryKey: ['subscriptions'] });
            onChanged();
          }} />}

        {canPasteKey && <form className="provider-key-form" onSubmit={event => { event.preventDefault(); if (keyValue.trim()) saveKey.mutate(); }}>
          <label className="field">
            <span>{t('providerKeyTitle')}</span>
            <input type="password" autoComplete="new-password" value={keyValue}
              placeholder={t('providerKeyPlaceholder')}
              onChange={event => setKeyValue(event.target.value)}
              data-testid={`connection-key-${connection.id}`} />
          </label>
          <button type="submit" className="button button-primary button-small"
            disabled={saveKey.isPending || !keyValue.trim()}>
            {saveKey.isPending ? t('working') : t('providerKeySave')}
          </button>
          <p className="hint">{t('providerKeyHint')}</p>
        </form>}
        {saveKey.error && <ErrorNotice error={saveKey.error} />}
      </div>
    </div>
    {packageLogin && <PackageLoginDrawer {...packageLogin} connectionId={connection.id}
      onClose={() => setPackageLogin(null)}
      onAuthorized={() => {
        void client.invalidateQueries({ queryKey: ['connection-models'] });
        void client.invalidateQueries({ queryKey: ['subscriptions'] });
        onChanged();
      }} />}
    {firstPartyLogin && <LoginDrawer provider={firstPartyLogin.provider} method={firstPartyLogin.method}
      connectionId={connection.id} name={connection.display_name} onClose={() => setFirstPartyLogin(null)}
      onAuthorized={() => {
        setFirstPartyLogin(null);
        void client.invalidateQueries({ queryKey: ['connection-models'] });
        void client.invalidateQueries({ queryKey: ['subscriptions'] });
        onChanged();
      }} />}
  </>;
}
