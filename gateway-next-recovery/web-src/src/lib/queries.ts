import { QueryClient, useQuery } from '@tanstack/react-query';
import { usePageVisible } from '../components/PageVisibility';
import { api, ApiError } from './api';
import type { InsightsWindowKey } from './types';
export const queryKeys = { health: ['health'], groups: ['groups'], insights: ['insights'], sources: ['sources'], keys: ['keys'], requests: ['requests'], plugins: ['plugins'], subscriptions: ['subscriptions'], routes: ['routes'], providers: ['providers'], providerGroups: ['providerGroups'] } as const;
export const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      staleTime: 15_000,
      refetchOnWindowFocus: false,
      retry: (attempt, error) => attempt < 1 && (!(error instanceof ApiError) || error.status === 0 || error.status >= 500),
    },
    mutations: { retry: false, gcTime: 0 },
  },
});
export const useHealth = () => useQuery({ queryKey: queryKeys.health, queryFn: ({ signal }) => api.health(signal) });
export const useSources = () => useQuery({ queryKey: queryKeys.sources, queryFn: ({ signal }) => api.sources(signal) });
export const useKeys = () => useQuery({ queryKey: queryKeys.keys, queryFn: ({ signal }) => api.keys(signal) });
export const useSubscriptions = () => useQuery({ queryKey: queryKeys.subscriptions, queryFn: ({ signal }) => api.subscriptions(signal) });
export const useGroups = () => useQuery({ queryKey: queryKeys.groups, queryFn: ({ signal }) => api.groups(signal) });
export const useRoutes = () => useQuery({ queryKey: queryKeys.routes, queryFn: async ({ signal }) => {
  const data = await api.routes(signal);
  if (!Array.isArray(data) || data.some(route =>
    !route || typeof route.alias !== 'string' || typeof route.source_id !== 'string' || typeof route.model !== 'string')) {
    throw new ApiError(200, 'INVALID_ROUTES', '', 'unexpectedResponse');
  }
  return data;
} });
export const useRequests = () => useQuery({ queryKey: queryKeys.requests, queryFn: ({ signal }) => api.requests(signal) });
/** Aggregated traffic for the overview. Keyed by window so switching windows is
 *  a cache hit after the first visit, and stale windows are dropped by gc. */
/**
 * How often the overview refreshes itself while it is on screen.
 *
 * Thirty seconds, and only in the foreground. The overview shows in-flight
 * requests — a number that is meaningless if it is a minute stale — so a static
 * page would be actively misleading rather than merely unhelpful. Every other
 * page stays manual, which is the existing rule: nothing refreshes under an
 * operator who is reading it, except this one panel whose subject is "right now".
 *
 * A hidden tab stops polling: `usePageVisible` is false there, so a console left
 * open overnight does not query a local box once a second for nothing.
 */
export const INSIGHTS_REFRESH_MS = 30_000;

export const useInsights = (window: InsightsWindowKey) => {
  const active = usePageVisible();
  return useQuery({
    queryKey: [...queryKeys.insights, window],
    queryFn: ({ signal }) => api.insights(window, signal),
    // Switching the window mounts a different cache key, so without a placeholder
    // the panels blank out to a loading state on every switch. `placeholderData`
    // keeps the previous window on screen until the new one arrives, which is what
    // a comparison control should do: the previous answer stays readable while the
    // next is fetched.
    placeholderData: (previous) => previous,
    enabled: active,
    refetchInterval: active ? INSIGHTS_REFRESH_MS : false,
    // False on purpose: a background tab is not "now", and the operators's
    // activity is what makes the number worth reading.
    refetchIntervalInBackground: false,
    // A poll that fails should not replace a readable panel with an error; the
    // stale figure plus its timestamp is more useful than a red box. The manual
    // refresh button still reports failures.
    refetchOnWindowFocus: true,
  });
};
export const usePlugins = () => useQuery({ queryKey: queryKeys.plugins, queryFn: async ({ signal }) => {
  const data = await api.plugins(signal);
  if (!data || !Array.isArray(data.plugins) || !Array.isArray(data.skipped) || data.plugins.some(plugin =>
    !plugin || typeof plugin.id !== 'string' || typeof plugin.name !== 'string' ||
    [plugin.auth_schema, plugin.source_schema].some(schema => schema != null && (!Array.isArray(schema.fields) || schema.fields.some(field =>
      !field || typeof field.id !== 'string' || typeof field.label?.default !== 'string'))))) {
    throw new ApiError(200, 'INVALID_PLUGIN_CATALOG', '', 'unexpectedResponse');
  }
  return data;
} });
export const useProviders = () => useQuery({ queryKey: queryKeys.providers, queryFn: async ({ signal }) => {
  const data = await api.providers(signal);
  // A malformed catalogue is not an empty catalogue: rendering it as "no
  // platforms" would tell the operator there is nothing to add.
  if (!data || !Array.isArray(data.providers) || !Array.isArray(data.skipped) || data.providers.some(provider =>
    !provider || typeof provider.id !== 'string' || typeof provider.group !== 'string' ||
    typeof provider.login !== 'string' || typeof provider.base_url !== 'string' ||
    typeof provider.plugin_id !== 'string' || typeof provider.name?.default !== 'string')) {
    throw new ApiError(200, 'INVALID_PROVIDER_CATALOG', '', 'unexpectedResponse');
  }
  return data;
} });
export const useProviderGroups = () => useQuery({ queryKey: queryKeys.providerGroups, queryFn: ({ signal }) => api.providerGroups(signal) });
import type { VerificationState } from './types';
export function hasActiveVerification(state?: VerificationState): boolean {
  return Boolean(state?.batches.some(batch => batch.queued > 0 || batch.running > 0 || batch.jobs.some(job => job.status === 'queued' || job.status === 'running')));
}
export function useVerification(id?: string, poll = true) {
  const active = usePageVisible();
  return useQuery({ queryKey: ['verification', id], queryFn: ({ signal }) => api.verification(id!, signal), enabled: Boolean(id) && active,
    staleTime: 0, retry: false, refetchIntervalInBackground: true, refetchInterval: query => active && poll && hasActiveVerification(query.state.data) ? 1000 : false });
}
export async function refreshVerification(id?: string): Promise<void> {
  await queryClient.invalidateQueries({ queryKey: id ? ['verification', id] : ['verification'] });
}
export async function refreshSources(): Promise<void> {
  await Promise.all([queryClient.invalidateQueries({ queryKey: queryKeys.sources }), queryClient.invalidateQueries({ queryKey: queryKeys.health })]);
}
export async function refreshRequests(): Promise<void> {
  await Promise.all([queryClient.invalidateQueries({ queryKey: ['verification'] }), queryClient.invalidateQueries({ queryKey: queryKeys.requests }), queryClient.invalidateQueries({ queryKey: queryKeys.health }), queryClient.invalidateQueries({ queryKey: queryKeys.sources })]);
}
