import { ShieldCheck } from 'lucide-react';
import { usePreferences } from '../../components/Preferences';
import { CopyValue } from '../../components/CopyValue';
import { Modal } from '../../components/Modal';
export interface SecretValue { token: string; label: string; rotated: boolean }
export interface SecretDialogProps { secret: SecretValue; onClose: () => void; onSaved: () => void }
export function SecretDialog({ secret, onClose, onSaved }: SecretDialogProps) {
  const { t } = usePreferences();
  return <Modal title={t(secret.rotated ? 'keyRotated' : 'keyCreated')} onClose={onClose}><div className="modal-body stack">
    <div className="notice notice-warning"><ShieldCheck size={20} /><p>{t('oneTimeSecret')}</p></div><strong>{secret.label}</strong>
    <CopyValue value={secret.token} label={t('oneTimeSecret')} secret />
    <p className="hint">{t('keySecurity')}</p><div className="actions form-actions"><button className="button button-primary" onClick={onSaved}>{t('secretDismiss')}</button></div>
  </div></Modal>;
}
