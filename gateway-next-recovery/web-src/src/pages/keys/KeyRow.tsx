import { useState } from 'react';
import { useMutation } from '@tanstack/react-query';
import { KeyRound, Power, RotateCw, Trash2 } from 'lucide-react';
import type { AccessKey } from '../../lib/types';
import { api } from '../../lib/api';
import { queryClient, queryKeys } from '../../lib/queries';
import { formatDate } from '../../lib/format';
import type { MessageKey } from '../../i18n';
import { usePreferences } from '../../components/Preferences';
import { useConfirm } from '../../components/Confirm';
import { Badge, ErrorNotice, SuccessNotice } from '../../components/UI';
import type { SecretValue } from './SecretDialog';
export interface KeyRowProps { accessKey: AccessKey; onSecret: (secret: SecretValue) => void; locked: boolean }
export function KeyRow({ accessKey, onSecret, locked }: KeyRowProps) {
  const { t, language } = usePreferences();
  const [notice, setNotice] = useState<MessageKey | null>(null);
  const { ask, dialog } = useConfirm();
  const mutation = useMutation({
    mutationFn: async (action: 'rotate' | 'toggle' | 'delete') => {
      setNotice(null);
      if (action === 'rotate') {
        const result = await api.rotateKey(accessKey.id);
        onSecret({ token: result.token, label: result.key.label, rotated: true });
      } else if (action === 'toggle') { await api.enableKey(accessKey.id, !accessKey.enabled); setNotice('keyToggled'); }
      else { await api.deleteKey(accessKey.id); }
    },
    onSuccess: () => { void queryClient.invalidateQueries({ queryKey: queryKeys.keys }); },
  });
  async function act(action: 'rotate' | 'toggle' | 'delete') {
    const confirmation = action === 'rotate' ? t('rotateConfirm', { name: accessKey.label }) : action === 'delete' ? t('deleteKeyConfirm', { name: accessKey.label }) : '';
    if (confirmation && !(await ask(confirmation))) return;
    mutation.mutate(action);
  }
  const busy = locked || mutation.isPending;
  return <><article className="key-row" data-testid={`key-${accessKey.id}`}><div className="key-main"><KeyRound size={18} /><div className="key-identity"><h3>{accessKey.label}</h3><p><code aria-label={t('keyPrefix')}>{accessKey.prefix}…</code><span>{t('created')} {formatDate(accessKey.created_at, language, t('unknown'))}</span></p></div>
    <Badge tone={accessKey.enabled ? 'good' : 'neutral'}>{t(accessKey.enabled ? 'enabled' : 'disabled')}</Badge>
    <div className="actions"><button data-testid={`key-rotate-${accessKey.id}`} className="button button-small" disabled={busy} onClick={() => act('rotate')}><RotateCw size={14} />{t('rotate')}</button><button className="button button-small" disabled={busy} onClick={() => act('toggle')}><Power size={14} />{t(accessKey.enabled ? 'disable' : 'enable')}</button><button className="icon-button button-danger" disabled={busy} onClick={() => act('delete')} aria-label={`${t('delete')} ${accessKey.label}`}><Trash2 size={16} /></button></div>
    </div>
    {mutation.isPending && <p role="status" className="hint">{t('working')}</p>}{mutation.error && <ErrorNotice error={mutation.error} />}{notice && <SuccessNotice>{t(notice)}</SuccessNotice>}
  </article>{dialog}</>;
}
