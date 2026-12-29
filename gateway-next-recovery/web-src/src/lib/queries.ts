import { QueryClient, useQuery } from '@tanstack/react-query';
import { usePageVisible } from '../components/PageVisibility';
import { api, ApiError } from './api';
import type { InsightsWindowKey } from './types';
export const queryKeys = { health: ['health'], groups: ['groups'], insights: ['insights'], keys: ['keys'], requests: ['requests'], subscriptions: ['subscriptions'], routes: ['routes'], otlp: ['otlp'], providers: ['providers'], providerGroups: ['providerGroups'], providerConnections: ['providerConnections'] } as const;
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
export const useKeys = () => useQuery({ queryKey: queryKeys.keys, queryFn: ({ signal }) => api.keys(signal) });
export const useSubscriptions = () => useQuery({ queryKey: queryKeys.subscriptions, queryFn: ({ signal }) => api.subscriptions(signal) });
export const useGroups = () => useQuery({ queryKey: queryKeys.groups, queryFn: ({ signal }) => api.groups(signal) });
/** The order a group will actually use. Loaded only when a group is opened: a
 *  `free` group can hold thousands of members and this walks all of them. */
/** The order a group will actually use, for the console's preview.
 *
 * Deliberately uncached: it is a snapshot of live state (which member is
 * resting, which allowance is about to expire), so a reading kept from fifteen
 * seconds ago can show an order the gateway is no longer using. Re-expanding
 * the group re-reads it. */
/**
 * The strategies a group may name: the built-ins plus whatever an enabled
 * gateway package declares. Cached briefly — a package's strategies only change
 * when it is installed, enabled or updated.
 */
export const useStrategies = (enabled: boolean) => useQuery({
  queryKey: ['strategies'],
  queryFn: () => api.strategies(),
  enabled,
  staleTime: 60_000,
});

export const useGroupPlan = (name: string, enabled: boolean) => useQuery({
  queryKey: ['group-plan', name],
  queryFn: () => api.groupPlan(name),
  enabled,
  staleTime: 0,
  gcTime: 0,
  refetchOnMount: 'always',
  retry: false,
});
/** The allowance outlook, for the overview panel and the per-connection badge.
 *
 * Deliberately uncached, like the group plan: it describes live state (which
 * allowance is about to lapse), so a reading kept from fifteen seconds ago can
 * warn about something that already happened.
 */
export const useAllowanceOutlook = () => useQuery({
  queryKey: ['allowance-outlook'],
  queryFn: ({ signal }) => api.allowances(signal),
  // No `gcTime: 0` here: the overview panel and the Providers usage panel mount
  // at different times, and dropping the entry between them would make the
  // second one refetch for no reason.
  staleTime: 0,
  refetchOnMount: 'always',
  retry: false,
});

export const useRequests = () => useQuery({ queryKey: queryKeys.requests, queryFn: ({ signal }) => api.requests(signal) });
export const useOtlp = () => {
  const active = usePageVisible();
  return useQuery({
    queryKey: queryKeys.otlp,
    queryFn: ({ signal }) => api.otlp(signal),
    enabled: active,
    refetchInterval: active ? 5000 : false,
    refetchIntervalInBackground: false,
  });
};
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
export const useProviderConnections = () => useQuery({ queryKey: queryKeys.providerConnections, queryFn: ({ signal }) => api.providerConnections(signal) });
export async function refreshRequests(): Promise<void> {
  await Promise.all([queryClient.invalidateQueries({ queryKey: queryKeys.requests }), queryClient.invalidateQueries({ queryKey: queryKeys.health })]);
}
