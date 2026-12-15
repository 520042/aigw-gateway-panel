import { useState } from 'react';
import { useMutation } from '@tanstack/react-query';
import { api, ApiError } from '../../lib/api';
import type { ModelCheckResult, ProviderConnection, ProviderConnectionModel } from '../../lib/types';
import { ModelPages } from '../../components/ModelPages';
import { usePreferences } from '../../components/Preferences';
import { Badge } from '../../components/UI';

type Result = { value: ModelCheckResult } | { error: string };

export function ConnectionModelChecks({ connection, rows, filterKey, empty }: {
  connection: ProviderConnection;
  rows: ProviderConnectionModel[];
  filterKey: string;
  empty: string;
}) {
  const { t } = usePreferences();
  const [results, setResults] = useState<Record<string, Result>>({});
  const check = useMutation({
    mutationFn: (model: string) => api.checkProviderModel(connection.id, model),
    retry: false,
    onSuccess: (value, model) => setResults(old => ({ ...old, [model]: { value } })),
    onError: (error, model) => setResults(old => ({ ...old, [model]: { error: error instanceof ApiError ? error.code : 'NETWORK_ERROR' } })),
  });
  const canCheck = connection.enabled && connection.capabilities.includes('chat');
  return <>
    {!!rows.length && <p className="hint">{t('modelCheckHint')}</p>}
    <ModelPages key={filterKey} rows={rows}>{page => <div className="model-list model-list-bounded">
      {page.map(model => {
        const running = check.isPending && check.variables === model.model;
        const result: Result | undefined = Object.hasOwn(results, model.model) ? results[model.model] : undefined;
        const value = result && 'value' in result ? result.value : null;
        return <div className="model-row" key={model.model}>
          <code>{model.model}</code>
          {model.owned_by && <span className="hint">{model.owned_by}</span>}
          {model.free && <Badge tone="good">{t('modelFree')}</Badge>}
          {!!model.rate && <span className="hint">{t('modelRate', { rate: model.rate })}</span>}
          <button type="button" className="button button-small" disabled={!canCheck || check.isPending}
            aria-label={t('modelCheckLabel', { model: model.model })} onClick={() => check.mutate(model.model)}>
            {running ? t('modelCheckRunning') : t('modelCheckAction')}
          </button>
          {!running && result && <div className="hint" role="status">
            <span>{value?.outcome === 'available' ? t('modelCheckAvailable') : value?.outcome === 'inconclusive' ? t('modelCheckInconclusive') : t('modelCheckFailed')}
              {value && ` · ${t('modelCheckDuration', { ms: value.duration_ms })}`}</span>
            {value?.code && <code>{value.code}</code>}
            {'error' in result && <code>{result.error}</code>}
          </div>}
        </div>;
      })}
      {!rows.length && <p className="hint">{empty}</p>}
    </div>}</ModelPages>
  </>;
}
