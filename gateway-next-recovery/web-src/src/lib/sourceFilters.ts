import type { Source } from './types';
export type SourceFilter = 'all' | 'enabled' | 'disabled' | 'demo' | 'attention';
export function filterSources(sources: Source[], query: string, filter: SourceFilter): Source[] {
  const text = query.trim().toLocaleLowerCase();
  return sources.filter(source => {
    const statusMatches = filter === 'all' || (filter === 'enabled' && source.enabled)
      || (filter === 'disabled' && !source.enabled) || (filter === 'demo' && source.is_demo)
      || (filter === 'attention' && source.enabled && !source.is_demo
        && !['verified', 'reachable'].includes(source.status));
    return statusMatches && (!text || [source.name, source.id, source.base_url, ...source.models].some(value => value.toLocaleLowerCase().includes(text)));
  });
}
export function routeAvailability(sources: Source[]): 'noSources' | 'allDisabled' | 'noModels' | 'ready' {
  if (!sources.length) return 'noSources';
  const enabled = sources.filter(source => source.enabled);
  if (!enabled.length) return 'allDisabled';
  return enabled.some(source => source.models.length) ? 'ready' : 'noModels';
}
