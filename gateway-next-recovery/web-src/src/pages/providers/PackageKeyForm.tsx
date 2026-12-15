import { useState } from 'react';
import { useMutation } from '@tanstack/react-query';
import { api } from '../../lib/api';
import { usePreferences } from '../../components/Preferences';
import { ErrorNotice } from '../../components/UI';
import type { RuntimePrompt } from '../../lib/providers';
import type { SubscriptionAccount } from '../../lib/types';

/**
 * An API-key package sign-in, inline in the card.
 *
 * It used to be a right-hand drawer like every OAuth method. A key form has no
 * QR, no polling and no redirect, so opening a panel for it was pure ceremony.
 */
export function PackageKeyForm({
  packageId,
  providerId,
  connectionId,
  methodIndex,
  label,
  prompts,
  onSaved,
  onCancel,
}: {
  packageId: string;
  providerId: string;
  connectionId?: string;
  methodIndex: number;
  label: string;
  prompts: RuntimePrompt[];
  onSaved: (account: SubscriptionAccount) => void;
  onCancel: () => void;
}) {
  const { t } = usePreferences();
  const [key, setKey] = useState('');
  const [answers, setAnswers] = useState<Record<string, string>>({});
  const save = useMutation({
    mutationFn: () => api.savePackageAccount(packageId, {
      provider_id: providerId,
      method_index: methodIndex,
      key: key.trim(),
      inputs: answers,
      ...(connectionId ? { connection_id: connectionId } : {}),
    }),
    onSuccess: onSaved,
  });
  return <form className="provider-key-form" data-testid="package-key-form"
    onSubmit={event => { event.preventDefault(); if (key.trim()) save.mutate(); }}>
    <strong>{label}</strong>
    <label className="field">
      <span>{t('providerKeyTitle')}</span>
      <input type="password" autoComplete="new-password" value={key}
        placeholder={t('providerKeyPlaceholder')} data-testid="package-key-input"
        onChange={event => setKey(event.target.value)} />
    </label>
    {prompts.map(prompt => <label className="field" key={prompt.key}>
      <span>{prompt.message || prompt.key}</span>
      {prompt.options?.length
        ? <select value={answers[prompt.key] ?? ''}
          onChange={event => setAnswers(current => ({ ...current, [prompt.key]: event.target.value }))}>
          <option value="">—</option>
          {prompt.options.map(option => <option key={option.value} value={option.value}>{option.label}</option>)}
        </select>
        : <input type={prompt.kind === 'password' ? 'password' : 'text'}
          value={answers[prompt.key] ?? ''} placeholder={prompt.placeholder}
          onChange={event => setAnswers(current => ({ ...current, [prompt.key]: event.target.value }))} />}
    </label>)}
    {save.error && <ErrorNotice error={save.error} />}
    <div className="actions">
      <button type="submit" className="button button-primary button-small"
        disabled={save.isPending || !key.trim()}>
        {save.isPending ? t('working') : t('providerKeySave')}
      </button>
      <button type="button" className="button button-small" onClick={onCancel}>{t('cancel')}</button>
    </div>
  </form>;
}
