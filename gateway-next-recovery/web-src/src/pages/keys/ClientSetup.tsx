import { useState } from 'react';
import { useQueries } from '@tanstack/react-query';
import { CopyValue } from '../../components/CopyValue';
import { usePreferences } from '../../components/Preferences';
import { useKeys, useProviderConnections } from '../../lib/queries';
import { api } from '../../lib/api';
import { clientExamples, clientRoutes, selectedClientRoute } from '../../lib/clientExamples';

// Local until the parent page integrates these labels into shared translations.
const labels = {
  en: {
    title: 'Client setup', description: 'Choose the model of an enabled connection. Examples use an explicit model@connection-id route.',
    endpoint: 'OpenAI-compatible base URL', model: 'Connection model', placeholder: 'Choose a model and connection',
    loading: 'Loading connections…', failed: 'Connections could not be loaded. Examples are unavailable until they refresh successfully.',
    noRoutes: 'No enabled connection has a model. Sync models and enable a connection under Providers.',
    choose: 'Select a model and connection to generate examples.', stale: 'The selected route is no longer available. Choose a route again.',
    unavailable: 'Previously selected route (unavailable)',
    keyLoading: 'Checking access keys…', keyFailed: 'Access keys could not be checked. Use an enabled gateway access key.',
    noKey: 'No enabled gateway access key. Create or enable one above before running examples.',
    prerequisite: 'In your terminal, first export GATEWAY_API_KEY with your gateway access key. Never use an upstream source secret. Do not paste credentials here.',
    runtime: 'curl: POSIX shell. JavaScript fetch: Node.js 18+ with GATEWAY_API_KEY exported in the same environment.',
    curl: 'curl example', fetch: 'Node.js fetch example',
  },
  zh: {
    title: '客户端接入', description: '选择已启用连接的模型，示例使用明确的 model@连接ID 路由。',
    endpoint: 'OpenAI 兼容基础地址', model: '连接模型', placeholder: '请选择模型与连接',
    loading: '正在加载连接…', failed: '无法加载连接，刷新成功后才能生成示例。',
    noRoutes: '没有已启用且包含模型的连接。请在「接入连接」页同步模型并启用。',
    choose: '请选择模型与连接以生成示例。', stale: '所选路由已不可用，请重新选择路由。',
    unavailable: '之前选择的路由（已不可用）',
    keyLoading: '正在检查访问密钥…', keyFailed: '无法检查访问密钥，请确保使用已启用的网关访问密钥。',
    noKey: '没有已启用的网关访问密钥，请先在上方创建或启用密钥再运行示例。',
    prerequisite: '请先在终端通过 export 设置 GATEWAY_API_KEY，值为网关访问密钥。切勿使用上游来源密钥，也不要在此粘贴凭据。',
    runtime: 'curl 使用 POSIX shell；JavaScript fetch 使用 Node.js 18+，并在同一环境中导出 GATEWAY_API_KEY。',
    curl: 'curl 示例', fetch: 'Node.js fetch 示例',
  },
} as const;

export function ClientSetup() {
  const { language } = usePreferences();
  const text = labels[language];
  const connections = useProviderConnections();
  const modelQueries = useQueries({ queries: (connections.data ?? []).map(connection => ({
    queryKey: ['connection-models', connection.id],
    queryFn: () => api.providerConnectionModels(connection.id),
    enabled: connection.enabled && connection.capabilities.includes('models'),
    retry: false,
  })) });
  const sources = {
    isPending: connections.isPending || modelQueries.some(query => query.isPending),
    isError: connections.isError,
    data: (connections.data ?? []).map((connection, index) => ({
      id: connection.id,
      name: connection.display_name,
      enabled: connection.enabled && connection.capabilities.includes('models'),
      models: modelQueries[index]?.data?.map(model => model.model) ?? [],
    })),
  };
  const keys = useKeys();
  const [selection, setSelection] = useState('');
  const routes = clientRoutes(sources.data ?? []);
  const selected = selectedClientRoute(routes, selection);
  const stale = Boolean(selection) && !selected;
  const examples = !sources.isPending && !sources.isError && selected
    ? clientExamples(location.origin, selected.model) : undefined;
  const sourceNotice = sources.isPending ? text.loading : sources.isError ? text.failed
    : stale ? text.stale : !routes.length ? text.noRoutes : !selected ? text.choose : undefined;
  const keyNotice = keys.isPending ? text.keyLoading : keys.isError ? text.keyFailed
    : !keys.data?.some(key => key.enabled) ? text.noKey : undefined;

  return <section className="panel stack" aria-label={text.title}>
    <div><h2>{text.title}</h2><p className="hint">{text.description}</p></div>
    <div><p className="hint">{text.endpoint}</p><CopyValue value={`${location.origin}/v1`} label={text.endpoint} /></div>
    <label>{text.model}<select value={selection} disabled={sources.isPending || sources.isError || !routes.length} onChange={event => setSelection(event.target.value)}>
      <option value="">{text.placeholder}</option>
      {stale && <option value={selection} disabled>{text.unavailable}</option>}
      {routes.map(route => <option key={route.id} value={route.id}>{route.model} — {route.sourceName}</option>)}
    </select></label>
    {sourceNotice && <p className="hint" role="status">{sourceNotice}</p>}
    {keyNotice && <p className="hint" role="status">{keyNotice}</p>}
    <p className="hint">{text.prerequisite}</p><p className="hint">{text.runtime}</p>
    {examples && <><div><h3>{text.curl}</h3><CopyValue value={examples.curl} label={text.curl} /></div>
      <div><h3>{text.fetch}</h3><CopyValue value={examples.fetch} label={text.fetch} /></div></>}
  </section>;
}
