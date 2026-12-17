import { useState, type FormEvent } from 'react';
import { useMutation } from '@tanstack/react-query';
import { KeyRound, Plus } from 'lucide-react';
import { api } from '../lib/api';
import { queryClient, queryKeys, useKeys } from '../lib/queries';
import { usePreferences } from '../components/Preferences';
import { useConfirm } from '../components/Confirm';
import { ClientSetup } from './keys/ClientSetup';
import { EmptyState, ErrorNotice, Field, Loading, PageHeading, RefreshButton } from '../components/UI';
import { KeyRow } from './keys/KeyRow';
import { SecretDialog, type SecretValue } from './keys/SecretDialog';

export function KeysPage() {
  const { t } = usePreferences();
  const query = useKeys();
  const { ask, dialog } = useConfirm();
  const [label, setLabel] = useState('');
  const [secret, setSecret] = useState<SecretValue | null>(null);
  const mutation = useMutation({
    mutationFn: async () => {
      const result = await api.createKey(label.trim());
      setSecret({ token: result.token, label: result.key.label, rotated: false });
      return result.key; // Never keep the one-time token in Query's mutation cache.
    },
    onSuccess: () => { setLabel(''); void queryClient.invalidateQueries({ queryKey: queryKeys.keys }); },
  });
  function submit(event: FormEvent) { event.preventDefault(); if (label.trim() && !mutation.isPending && !secret) mutation.mutate(); }
  return <div className="page stack"><PageHeading title={t('keys')} description={t('keysDesc')}><RefreshButton refresh={() => { void query.refetch(); }} busy={query.isFetching} /></PageHeading>
    <section className="panel key-create"><div><h2><KeyRound size={18} />{t('createKey')}</h2><p className="hint">{t('noKeysDesc')}</p></div>
      <form className="key-create-form" onSubmit={submit}><Field label={t('keyLabel')}><input data-testid="key-label" value={label} onChange={event => setLabel(event.target.value)} placeholder={t('keyPlaceholder')} required maxLength={120} disabled={mutation.isPending} /></Field>
        <button data-testid="key-create" className="button button-primary" disabled={!label.trim() || mutation.isPending || Boolean(secret)}><Plus size={16} />{t(mutation.isPending ? 'working' : 'createKey')}</button></form>
      {mutation.error && <ErrorNotice error={mutation.error} />}
    </section>
    {query.error && <ErrorNotice error={query.error} retry={() => { void query.refetch(); }} />}
    <section className="panel">{query.isPending ? <Loading /> : !query.data?.length ? <EmptyState title={t('noKeys')} description={t('noKeysDesc')} /> : <div className="key-list">{query.data.map(key => <KeyRow key={key.id} accessKey={key} onSecret={setSecret} locked={Boolean(secret) || mutation.isPending} />)}</div>}</section>
    <ClientSetup />
    {secret && <SecretDialog secret={secret} onClose={() => { void ask(t('secretDismissConfirm')).then(ok => { if (ok) setSecret(null); }); }} onSaved={() => setSecret(null)} />}
    {dialog}
  </div>;
}
