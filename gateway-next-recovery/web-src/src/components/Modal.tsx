import { useEffect, useRef, type ReactNode } from 'react';
import { X } from 'lucide-react';
import { usePreferences } from './Preferences';
import { PreferenceControls } from './PreferenceControls';
import { usePageVisible } from './PageVisibility';
export interface ModalProps { title: string; children: ReactNode; onClose: () => void; busy?: boolean; wide?: boolean }
export function Modal({ title, children, onClose, busy = false, wide = false }: ModalProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const { t } = usePreferences();
  const active = usePageVisible();
  useEffect(() => {
    const dialog = ref.current;
    if (active && !dialog?.open) dialog?.showModal();
    if (!active && dialog?.open) dialog.close();
    return () => { dialog?.close(); };
  }, [active]);
  return <dialog ref={ref} className={`modal${wide ? ' modal-wide' : ''}`} aria-label={title}
    onCancel={event => { event.preventDefault(); if (!busy) onClose(); }}>
    <div className="modal-header"><h2>{title}</h2><div className="modal-tools"><PreferenceControls modal /><button className="icon-button" aria-label={t('close')} onClick={onClose} disabled={busy}><X size={18} /></button></div></div>
    {children}
  </dialog>;
}
