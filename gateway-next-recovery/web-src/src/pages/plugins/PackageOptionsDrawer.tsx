import { useEffect, useState } from 'react';
import { api } from '../../lib/api';
import { usePreferences } from '../../components/Preferences';
import { Drawer } from '../../components/Drawer';
import { ErrorNotice, Loading, SuccessNotice } from '../../components/UI';
import { sanitize } from '../../lib/format';
import type { PackageOptions } from '../../lib/types';

/**
 * A package's `magpie.options`, overridden by the operator.
 *
 * Magpie shows the same JSON editor in a plugin's row for a middleware, a routing
 * strategy and anything else that reads `ctx.options`. The package's own defaults
 * are shown as the starting point; saving a value that is not an object is
 * refused by the gateway, and clearing the override goes back to the defaults
 * rather than to an empty configuration.
 */
export function PackageOptionsDrawer({ packageId, name, onClose }: {
  packageId: string;
  name: string;
  onClose: () => void;
}) {
  const { t } = usePreferences();
  const [value, setValue] = useState<PackageOptions | null>(null);
  const [draft, setDraft] = useState('');
  const [error, setError] = useState<unknown>(null);
  const [localError, setLocalError] = useState<string | null>(null);
  const [outcome, setOutcome] = useState<'saved' | 'cleared' | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let cancelled = false;
    api.packageOptions(packageId)
      .then(options => {
        if (cancelled) return;
        setValue(options);
        setDraft(JSON.stringify(options.options ?? options.defaults ?? {}, null, 2));
      })
      .catch(reason => { if (!cancelled) setError(reason); });
    return () => { cancelled = true; };
  }, [packageId]);

  const save = async (options: unknown) => {
    setBusy(true);
    setError(null);
    setLocalError(null);
    setOutcome(null);
    try {
      const next = await api.savePackageOptions(packageId, options);
      setValue(next);
      setDraft(JSON.stringify(next.options ?? next.defaults ?? {}, null, 2));
      setOutcome(options === null ? 'cleared' : 'saved');
    } catch (reason) {
      setError(reason);
    } finally {
      setBusy(false);
    }
  };

  const saveDraft = () => {
    let parsed: unknown;
    try {
      parsed = JSON.parse(draft);
    } catch {
      // The editor keeps the operator's text; nothing is sent for invalid JSON.
      setLocalError(t('optionsInvalidJson'));
      return;
    }
    if (parsed === null || typeof parsed !== 'object' || Array.isArray(parsed)) {
      setLocalError(t('optionsNotObject'));
      return;
    }
    void save(parsed);
  };

  return <Drawer title={t('optionsTitle', { name })} onClose={onClose} busy={busy} testId="package-options-drawer">
    <div className="package-options stack">
      <p className="hint">{t('optionsHint')}</p>
      {error !== null && <ErrorNotice error={error} />}
      {localError && <p className="notice notice-error" role="alert">{sanitize(localError)}</p>}
      {outcome && <SuccessNotice>{t(outcome === 'cleared' ? 'optionsCleared' : 'optionsSaved')}</SuccessNotice>}
      {!value && error === null && <Loading />}
      {value && <>
        <label className="field">
          <span>{t('optionsEditor')}</span>
          <textarea className="code-input" rows={12} value={draft} disabled={busy}
            data-testid="package-options-input"
            onChange={event => { setDraft(event.target.value); setLocalError(null); setOutcome(null); }} />
        </label>
        {value.defaults && <section className="panel options-defaults">
          <h3>{t('optionsDefaults')}</h3>
          <pre>{sanitize(JSON.stringify(value.defaults, null, 2))}</pre>
          <p className="hint">{t('optionsDefaultsHint')}</p>
        </section>}
        {!value.defaults && <p className="hint">{t('optionsNoDefaults')}</p>}
        <div className="actions">
          <button type="button" className="button button-primary" data-testid="package-options-save"
            disabled={busy} onClick={saveDraft}>{t('optionsSave')}</button>
          <button type="button" className="button" data-testid="package-options-clear"
            disabled={busy || !value.options} onClick={() => { void save(null); }}>{t('optionsClear')}</button>
        </div>
        <p className="hint">{t('optionsEffectiveHint')}</p>
      </>}
    </div>
  </Drawer>;
}
