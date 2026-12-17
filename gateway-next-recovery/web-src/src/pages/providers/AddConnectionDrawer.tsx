import { useMemo, useState } from 'react';
import { ArrowLeft, KeyRound, Plus, Search } from 'lucide-react';
import { api, ApiError } from '../../lib/api';
import { queryClient, queryKeys, useProviderConnections, useProviders } from '../../lib/queries';
import { usePreferences } from '../../components/Preferences';
import { Drawer } from '../../components/Drawer';
import { Badge, EmptyState, ErrorNotice, Loading } from '../../components/UI';
import {
  GROUP_LABEL, LOGIN_LABEL, PROVIDER_GROUPS, groupOf, loginIsDriven, providerMethods,
} from '../../lib/providers';
import {
  customDraft, providerDraft, providerName, type CustomProtocol,
} from '../../lib/connectionDraft';
import { describeErrorCode } from '../../i18n/errors';
import type {
  LoginMethod, Provider, ProviderConnection, ProviderConnectionInput, ProviderGroup,
} from '../../lib/types';

export interface AddConnectionResult {
  notice: string;
  login?: { provider: Provider; method: LoginMethod; name: string; draft?: ProviderConnectionInput };
}

interface Props {
  onClose: () => void;
  onCreated: (result: AddConnectionResult) => void;
}

type Step = 'pick' | 'setup' | 'custom';

/**
 * The default way to add an upstream.
 *
 * A connection used to require seven engineering fields typed by hand — the
 * provider id, implementation id and base URL were already in the catalogue, so
 * asking for them again was busywork that also let the two disagree. This
 * drawer derives every field from the chosen platform and asks only for what a
 * platform genuinely needs: a sign-in, an API key, or nothing.
 *
 * The custom path is the R4 shape: protocol, endpoint, key. Nothing else.
 */
export function AddConnectionDrawer({ onClose, onCreated }: Props) {
  const { t, language } = usePreferences();
  const catalogue = useProviders();
  const connections = useProviderConnections();
  const [step, setStep] = useState<Step>('pick');
  const [group, setGroup] = useState<ProviderGroup | 'all'>('all');
  const [search, setSearch] = useState('');
  const [selected, setSelected] = useState<Provider | null>(null);
  const [secret, setSecret] = useState('');
  const [protocol, setProtocol] = useState<CustomProtocol>('openai');
  const [endpoint, setEndpoint] = useState('');
  const [customKey, setCustomKey] = useState('');
  // Comma-separated model names for an endpoint without a model list.
  const [customModels, setCustomModels] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);

  const providers = catalogue.data?.providers ?? [];
  const counts = useMemo(() => {
    const map = new Map<ProviderGroup | 'all', number>([['all', providers.length]]);
    for (const provider of providers) {
      const key = groupOf(provider);
      map.set(key, (map.get(key) ?? 0) + 1);
    }
    return map;
  }, [providers]);

  const connected = useMemo(() => {
    const map = new Map<string, number>();
    for (const connection of connections.data ?? []) {
      map.set(connection.provider_id, (map.get(connection.provider_id) ?? 0) + 1);
    }
    return map;
  }, [connections.data]);

  const visible = useMemo(() => {
    const needle = search.trim().toLocaleLowerCase();
    return providers.filter(provider => {
      if (group !== 'all' && groupOf(provider) !== group) return false;
      if (!needle) return true;
      const name = providerName(provider, language).toLocaleLowerCase();
      return name.includes(needle)
        || provider.id.toLocaleLowerCase().includes(needle)
        || groupOf(provider).includes(needle);
    });
  }, [providers, group, search, language]);

  const methods = selected ? providerMethods(selected) : [];
  const driven = methods.filter(method => method.available && loginIsDriven(method.kind));
  const manual = methods.find(method => method.available && method.kind === 'manual');
  const keyless = !driven.length && !manual
    && (methods.some(method => method.kind === 'none') || selected?.login === 'none');

  function failureCode(failure: unknown): string {
    if (failure instanceof ApiError) return describeErrorCode(failure.code, language) ?? failure.code;
    return failure instanceof Error ? failure.message : t('error');
  }

  async function finish(connection: ProviderConnection) {
    void queryClient.invalidateQueries({ queryKey: queryKeys.providerConnections });
    if (selected?.static_models && (selected.models?.length ?? 0) > 0) {
      onCreated({ notice: t('addConnectionStaticSeeded', { count: selected.models!.length }) });
      return;
    }
    try {
      const models = await api.syncProviderConnection(connection.id);
      onCreated({ notice: t('addConnectionSynced', { count: models.length }) });
    } catch (failure) {
      // The connection exists; a catalogue refusal is a separate, retryable fact.
      // Deleting it would hide a working credential behind a transient failure.
      onCreated({ notice: t('addConnectionSyncFailed', { code: failureCode(failure) }) });
    }
  }

  async function submitPlatform(method?: LoginMethod) {
    if (!selected) return;
    const draft = providerDraft(selected, language, method, secret);
    setError(null);
    // Driven platform login saves the account before we create its connection.
    // Preset OAuth is separate: its completion does not return an account id.
    if (method && loginIsDriven(method.kind) && method.kind !== 'oauth') {
      onCreated({ notice: '', login: { provider: selected, method, name: draft.display_name, draft } });
      return;
    }
    setBusy(true);
    try {
      const connection = await api.createProviderConnection(draft);
      if (method?.kind === 'oauth') {
        onCreated({ notice: t('addConnectionLoginPending'), login: { provider: selected, method, name: connection.display_name } });
      } else {
        await finish(connection);
      }
    } catch (failure) {
      setError(failure);
    } finally {
      setBusy(false);
    }
  }

  async function submitCustom(event: React.FormEvent) {
    event.preventDefault();
    if (!endpoint.trim() || busy) return;
    setBusy(true);
    setError(null);
    try {
      const models = [...new Set(customModels.split(/[,，\s]+/).map(name => name.trim()).filter(Boolean))];
      const connection = await api.createProviderConnection(customDraft(protocol, endpoint, customKey, models));
      if (models.length) {
        // A declared list is the catalogue; asking a vendor that has no list
        // endpoint would only turn a working connection into a "sync failed".
        void queryClient.invalidateQueries({ queryKey: queryKeys.providerConnections });
        onCreated({ notice: t('addConnectionDeclaredSeeded', { count: models.length }) });
        return;
      }
      await finish(connection);
    } catch (failure) {
      setError(failure);
    } finally {
      setBusy(false);
    }
  }

  const title = step === 'custom' ? t('addConnectionCustom') : t('addConnection');

  return <Drawer title={title} onClose={onClose} busy={busy} wide testId="add-connection-drawer">
    {step === 'pick' && <>
      <p className="hint">{t('addConnectionHint')}</p>
      <div className="discover-bar">
        <label className="search-field discover-search">
          <Search size={16} />
          <input aria-label={t('addConnectionSearch')} placeholder={t('addConnectionSearch')}
            value={search} onChange={event => setSearch(event.target.value)} data-testid="add-connection-search" />
        </label>
      </div>
      <div className="discover-kinds" role="group" aria-label={t('addConnectionAll')}>
        <button type="button" className={`button button-small${group === 'all' ? ' button-primary' : ''}`}
          onClick={() => setGroup('all')} data-testid="add-connection-group-all">
          {t('addConnectionAll')}<em>{counts.get('all') ?? 0}</em>
        </button>
        {PROVIDER_GROUPS.map(value => <button key={value} type="button"
          className={`button button-small${group === value ? ' button-primary' : ''}`}
          onClick={() => setGroup(value)} data-testid={`add-connection-group-${value}`}>
          {t(GROUP_LABEL[value])}<em>{counts.get(value) ?? 0}</em>
        </button>)}
      </div>
      {catalogue.isPending ? <Loading /> : catalogue.error ? <ErrorNotice error={catalogue.error} retry={() => { void catalogue.refetch(); }} />
        : !visible.length ? <EmptyState title={t('addConnectionNone')} description={undefined}>
          <button type="button" className="button" onClick={() => { setSearch(''); setGroup('all'); }}>{t('clearFilter')}</button>
        </EmptyState>
        : <div className="provider-grid">{visible.map(provider => {
          const name = providerName(provider, language);
          const available = providerMethods(provider).filter(method => method.available && method.kind !== 'none');
          return <article className="panel provider-card" key={provider.id} data-testid={`add-provider-${provider.id}`}>
            <div className="provider-head">
              <div className="provider-identity">
                <h3>{name}</h3>
                <code>{provider.id}</code>
              </div>
              <Badge tone="neutral">{t(GROUP_LABEL[groupOf(provider)])}</Badge>
            </div>
            <p className="provider-url hint">{provider.base_url}</p>
            <div className="badges">
              {available.map(method => <span className="discover-chip" key={method.id}>
                {method.label?.translations?.[language === 'zh' ? 'zh-CN' : 'en'] ?? method.label?.default ?? t(LOGIN_LABEL[method.kind])}
              </span>)}
              {provider.static_models && <span className="discover-chip accent">{t('addConnectionStatic')}</span>}
              {!!provider.models?.length && <span className="discover-chip">{t('addConnectionModels', { count: provider.models.length })}</span>}
              {(connected.get(provider.id) ?? 0) > 0 && <span className="discover-chip good">
                {t('addConnectionConnected', { count: connected.get(provider.id) ?? 0 })}
              </span>}
            </div>
            <div className="actions">
              <button type="button" className="button button-small button-primary"
                onClick={() => { setSelected(provider); setSecret(''); setError(null); setStep('setup'); }}
                data-testid={`add-provider-choose-${provider.id}`}>
                {t('addConnectionChoose')}
              </button>
            </div>
          </article>;
        })}</div>}
      <div className="actions">
        <button type="button" className="button" onClick={() => { setError(null); setStep('custom'); }} data-testid="add-connection-custom">
          <Plus size={14} />{t('addConnectionCustom')}
        </button>
      </div>
    </>}

    {step === 'setup' && selected && <>
      <button type="button" className="button button-small" onClick={() => { setError(null); setStep('pick'); }} data-testid="add-connection-back">
        <ArrowLeft size={13} />{t('addConnectionBack')}
      </button>
      <div className="panel stack" data-testid="add-connection-setup">
        <div className="provider-head">
          <div className="provider-identity">
            <h2>{providerName(selected, language)}</h2>
            <code>{selected.id}</code>
          </div>
          <Badge tone="neutral">{t(GROUP_LABEL[groupOf(selected)])}</Badge>
        </div>
        <p className="hint">{selected.base_url}</p>
        {!!selected.models?.length && <p className="hint">{t('addConnectionModels', { count: selected.models.length })}</p>}
        {driven.length > 0 && <div className="stack">
          <h3>{t('addConnectionAuth')}</h3>
          <div className="actions">
            {driven.map(method => <button key={method.id} type="button" className="button button-primary"
              disabled={busy} onClick={() => void submitPlatform(method)}
              data-testid={`add-connection-login-${method.id}`}>
              <KeyRound size={14} />
              {method.label?.translations?.[language === 'zh' ? 'zh-CN' : 'en'] ?? method.label?.default ?? t('addConnectionLogin')}
            </button>)}
          </div>
        </div>}
        {manual && <form className="stack" onSubmit={event => { event.preventDefault(); void submitPlatform(manual); }}>
          <label className="field"><span>{t('addConnectionKey')}</span>
            <input type="password" value={secret} onChange={event => setSecret(event.target.value)}
              placeholder={t('addConnectionKeyPlaceholder')} autoComplete="new-password" data-testid="add-connection-key" />
          </label>
          <button type="submit" className="button button-primary" disabled={busy || !secret.trim()} data-testid="add-connection-submit">
            {busy ? t('addConnectionSyncing') : t('addConnectionSubmit')}
          </button>
        </form>}
        {keyless && <div className="stack">
          <p className="hint">{t('addConnectionKeyless')}</p>
          <button type="button" className="button button-primary" disabled={busy} onClick={() => void submitPlatform(undefined)}
            data-testid="add-connection-submit">
            {busy ? t('addConnectionSyncing') : t('addConnectionSubmit')}
          </button>
        </div>}
        {error != null && <ErrorNotice error={error} />}
      </div>
    </>}

    {step === 'custom' && <form className="stack" onSubmit={submitCustom} data-testid="add-connection-custom-form">
      <button type="button" className="button button-small" onClick={() => { setError(null); setStep('pick'); }}>
        <ArrowLeft size={13} />{t('addConnectionBack')}
      </button>
      <p className="hint">{t('addConnectionCustomHint')}</p>
      <fieldset className="stack"><legend>{t('protocol')}</legend>
        <div className="protocol-choices">
          <button type="button" className={`protocol-choice${protocol === 'openai' ? ' active' : ''}`}
            onClick={() => setProtocol('openai')} data-testid="add-custom-protocol-openai">
            <strong>{t('protocolOpenAi')}</strong>
            <span className="hint">{t('protocolOpenAiHint', { base: endpoint.trim() || '{base}' })}</span>
          </button>
          <button type="button" className={`protocol-choice${protocol === 'anthropic' ? ' active' : ''}`}
            onClick={() => setProtocol('anthropic')} data-testid="add-custom-protocol-anthropic">
            <strong>{t('protocolAnthropic')}</strong>
            <span className="hint">{t('protocolAnthropicHint', { base: endpoint.trim() || '{base}' })}</span>
          </button>
        </div>
      </fieldset>
      <label className="field"><span>{t('endpoint')}</span>
        <input value={endpoint} onChange={event => setEndpoint(event.target.value)}
          placeholder={t('endpointPlaceholder')} required data-testid="add-custom-endpoint" />
      </label>
      <label className="field"><span>{t('apiKey')}</span>
        <input type="password" value={customKey} onChange={event => setCustomKey(event.target.value)}
          placeholder={t('apiKeyPlaceholder')} autoComplete="new-password" data-testid="add-custom-key" />
      </label>
      <label className="field"><span>{t('addConnectionModelsOptional')}</span>
        <input value={customModels} onChange={event => setCustomModels(event.target.value)}
          placeholder={t('addConnectionModelsPlaceholder')} data-testid="add-custom-models" />
      </label>
      <p className="hint">{t('addConnectionModelsHint')}</p>
      {error != null && <ErrorNotice error={error} />}
      <div className="actions">
        <button type="submit" className="button button-primary" disabled={busy || !endpoint.trim()} data-testid="add-custom-submit">
          {busy ? t('addConnectionSyncing') : t('addConnectionSubmit')}
        </button>
        <button type="button" className="button" onClick={onClose}>{t('cancel')}</button>
      </div>
    </form>}
  </Drawer>;
}