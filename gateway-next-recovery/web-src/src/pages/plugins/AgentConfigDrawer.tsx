import { useEffect, useState } from 'react';
import { api } from '../../lib/api';
import { usePreferences } from '../../components/Preferences';
import { Drawer } from '../../components/Drawer';
import { Badge, ErrorNotice, Loading, SuccessNotice } from '../../components/UI';
import { sanitize } from '../../lib/format';
import type { AgentApplied, AgentPreview } from '../../lib/types';

/**
 * Configure a local application from its own agent package.
 *
 * Two steps, in this order, and never one without the other: the preview runs
 * the package's `connect` and lists **every** file and key that would change;
 * applying it requires the hash of that exact key set. Nothing is written before
 * the operator presses the button, and every touched file is backed up first —
 * the same rule magpie's own Agents page follows, and the constraint this gateway
 * is held to (`REQUIREMENTS.md` §3).
 *
 * A file this build cannot edit (YAML/TOML, a path outside the home directory)
 * is shown with its reason and blocks applying the whole set: a half-configured
 * agent is worse than an untouched one.
 */
export function AgentConfigDrawer({ packageId, name, onClose, onApplied }: {
  packageId: string;
  name: string;
  onClose: () => void;
  onApplied?: () => void;
}) {
  const { t } = usePreferences();
  const [model, setModel] = useState('');
  const [preview, setPreview] = useState<AgentPreview | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [busy, setBusy] = useState(false);
  const [applied, setApplied] = useState<AgentApplied | null>(null);
  const [restored, setRestored] = useState<string[] | null>(null);

  useEffect(() => {
    let cancelled = false;
    setError(null);
    api.agentPreview(packageId, { model: model || null })
      .then(value => { if (!cancelled) setPreview(value); })
      .catch(reason => { if (!cancelled) setError(reason); });
    return () => { cancelled = true; };
  }, [packageId, model]);

  // A different model is a different key set: a result from the previous one is
  // no longer what is on screen.
  useEffect(() => { setApplied(null); setRestored(null); }, [model]);

  const unsupported = preview?.files.filter(file => !file.supported && file.changes.length > 0) ?? [];
  const changes = preview?.files.reduce((sum, file) => sum + file.changes.length, 0) ?? 0;

  const applyChanges = async () => {
    if (!preview) return;
    setBusy(true);
    setError(null);
    try {
      const result = await api.agentApply(packageId, {
        confirm: true,
        paths_hash: preview.paths_hash,
        model: model || null,
      });
      setApplied(result);
      setPreview(await api.agentPreview(packageId, { model: model || null }));
      onApplied?.();
    } catch (reason) {
      setError(reason);
    } finally {
      setBusy(false);
    }
  };

  const restoreFiles = async () => {
    setBusy(true);
    setError(null);
    try {
      const result = await api.agentRestore(packageId);
      setRestored([...result.restored, ...result.removed]);
      setPreview(await api.agentPreview(packageId, { model: model || null }));
      onApplied?.();
    } catch (reason) {
      setError(reason);
    } finally {
      setBusy(false);
    }
  };

  const show = (value: unknown) => value === null || value === undefined
    ? t('agentConfigAbsent')
    : JSON.stringify(value);

  return <Drawer title={t('agentConfigTitle', { name })} onClose={onClose} busy={busy} testId="agent-config-drawer">
    <div className="agent-config stack">
      <p className="hint">{t('agentConfigHint')}</p>
      {error !== null && <ErrorNotice error={error} />}
      {restored && <SuccessNotice>{t('agentConfigRestored', { n: restored.length })}</SuccessNotice>}
      {applied && <SuccessNotice>
        {t('agentConfigApplied', { n: applied.applied.length })}
        <span className="agent-backup">{t('agentConfigBackup')} <code>{sanitize(applied.backup)}</code></span>
      </SuccessNotice>}
      {!preview && error === null && <Loading />}
      {preview && <>
        <dl className="agent-gateway">
          <div><dt>{t('agentConfigEndpoint')}</dt><dd><code>{sanitize(preview.gateway.v1)}</code></dd></div>
          <div><dt>{t('agentConfigKey')}</dt><dd><code>{sanitize(preview.gateway.key)}</code></dd></div>
        </dl>
        {preview.model_key && preview.models.length > 0 &&
          <label className="field">
            <span>{t('agentConfigModel')}</span>
            <select value={model} onChange={event => setModel(event.target.value)} data-testid="agent-config-model">
              <option value="">{t('agentConfigModelNone')}</option>
              {preview.models.map(entry => <option key={entry.id} value={entry.id}>{sanitize(entry.name)} · {sanitize(entry.id)}</option>)}
            </select>
          </label>}
        {preview.warnings.map(warning => <p className="hint" key={warning}>{sanitize(warning)}</p>)}
        {preview.files.map(file => <section className="panel agent-file" key={file.path}>
          <header>
            <div>
              <strong>{sanitize(file.display)}</strong>
              <div className="hint"><code>{sanitize(file.path)}</code></div>
            </div>
            <span className="agent-file-badges">
              <Badge tone={file.exists ? 'neutral' : 'accent'}>{t(file.exists ? 'agentConfigFileExists' : 'agentConfigFileNew')}</Badge>
              <Badge tone={file.supported ? 'good' : 'bad'}>{file.supported ? file.format : t('agentConfigUnsupported')}</Badge>
            </span>
          </header>
          {!file.supported && <p className="hint">{t('agentConfigUnsupportedWhy', { reason: file.reason ?? '' })}</p>}
          {file.supported && file.changes.length === 0 && <p className="hint">{t('agentConfigNoChanges')}</p>}
          {file.changes.length > 0 && <table className="table agent-changes">
            <thead><tr>
              <th>{t('agentConfigKeyColumn')}</th>
              <th>{t('agentConfigCurrent')}</th>
              <th>{t('agentConfigNext')}</th>
            </tr></thead>
            <tbody>
              {file.changes.map(change => <tr key={change.key} data-testid={`agent-change-${change.key}`}>
                <td><code>{sanitize(change.key)}</code></td>
                <td><code className="agent-value">{sanitize(show(change.current))}</code></td>
                <td><code className="agent-value">{sanitize(show(change.next))}</code></td>
              </tr>)}
            </tbody>
          </table>}
        </section>)}
        {preview.not_applied.length > 0 && <section className="panel agent-not-applied">
          <h3>{t('agentConfigNotApplied')}</h3>
          <ul>{preview.not_applied.map(note => <li key={note}>{sanitize(note)}</li>)}</ul>
        </section>}
        <div className="agent-actions">
          <button type="button" className="button button-primary" data-testid="agent-config-apply"
            disabled={busy || !changes || unsupported.length > 0}
            onClick={() => { void applyChanges(); }}>
            {t('agentConfigApply')}
          </button>
          <button type="button" className="button" data-testid="agent-config-restore"
            disabled={busy} onClick={() => { void restoreFiles(); }}>
            {t('agentConfigRestore')}
          </button>
        </div>
        <p className="hint">{t('agentConfigConfirmHint', { n: changes })}</p>
      </>}
    </div>
  </Drawer>;
}
