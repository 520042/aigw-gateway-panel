export interface ClientRoute { id: string; model: string; sourceName: string }
/** Connection-shaped input; the wire id is the connection id (`pc_...`). */
type RouteSource = { id: string; name: string; enabled: boolean; models: readonly string[] };

/** Keep selection identity separate from the explicit gateway model string. */
export function clientRoutes(sources: readonly RouteSource[]): ClientRoute[] {
  const routes = new Map<string, ClientRoute>();
  for (const source of sources) {
    if (!source.enabled) continue;
    for (const model of source.models) {
      if (!model.trim()) continue;
      const id = JSON.stringify([model, source.id]);
      routes.set(id, { id, model: `${model}@${source.id}`, sourceName: source.name });
    }
  }
  return [...routes.values()];
}

/** Never silently replace a deleted, disabled, or unselected route. */
export function selectedClientRoute(routes: readonly ClientRoute[], id: string): ClientRoute | undefined {
  return routes.find(route => route.id === id);
}

export function shellQuote(value: string): string {
  return `'${value.replace(/'/g, `'"'"'`)}'`;
}

/** Pure text generation: no credentials, storage, or requests are accepted/read. */
export function clientExamples(origin: string, model: string) {
  const baseUrl = `${new URL(origin).origin}/v1`;
  const endpoint = `${baseUrl}/chat/completions`;
  const body = { model, messages: [{ role: 'user', content: 'Hello' }], stream: false };
  const curl = [
    ': "${GATEWAY_API_KEY:?Export GATEWAY_API_KEY before running this example}"',
    `curl --request POST ${shellQuote(endpoint)} \\`,
    '  --header "Authorization: Bearer ${GATEWAY_API_KEY}" \\',
    "  --header 'Content-Type: application/json' \\",
    `  --data-raw ${shellQuote(JSON.stringify(body))}`,
  ].join('\n');
  const fetch = [
    'const apiKey = process.env.GATEWAY_API_KEY;',
    'if (!apiKey) throw new Error("Set GATEWAY_API_KEY before running this example");',
    `const response = await fetch(${JSON.stringify(endpoint)}, {`,
    '  method: "POST",',
    '  headers: { "Content-Type": "application/json", Authorization: "Bearer " + apiKey },',
    `  body: JSON.stringify(${JSON.stringify(body)}),`,
    '});',
    'if (!response.ok) throw new Error(`Gateway HTTP ${response.status}`);',
    'console.log(await response.json());',
  ].join('\n');
  return { baseUrl, curl, fetch };
}
