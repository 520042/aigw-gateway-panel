import type {
  CatalogueConnection, ProviderConnection, RouteGroupMember, RouteStrategy,
} from '../../lib/types';
import type { MessageKey } from '../../i18n';

export interface GroupTemplate {
  id: string;
  suggestedName: string;
  nameKey: MessageKey;
  descKey: MessageKey;
  reasonKey?: MessageKey;
  strategy: RouteStrategy;
  members: RouteGroupMember[];
  unavailable: boolean;
}

/** One model per connection, the one with the largest context window. */
function strongest(connection: CatalogueConnection): RouteGroupMember | null {
  const model = connection.models
    .filter(entry => entry.status !== 'deprecated')
    .sort((left, right) =>
      (right.context_window ?? 0) - (left.context_window ?? 0)
      || (right.max_output_tokens ?? 0) - (left.max_output_tokens ?? 0)
      || left.model.localeCompare(right.model))[0];
  return model ? { source_id: connection.id, model: model.model, weight: 1 } : null;
}

function callable(catalogue: CatalogueConnection[]): CatalogueConnection[] {
  return catalogue.filter(connection =>
    connection.enabled
    && connection.capabilities.includes('chat')
    && connection.capabilities.includes('models')
    && connection.models.some(model => model.status !== 'deprecated'));
}

/**
 * Ready-made groups from the operator's own models.
 *
 * These are prefills for the editor, never saved directly: the operator sees the
 * members and can change them before pressing Save. Strength is estimated from
 * the context window because neither latency nor a release date is in the local
 * catalogue; the card says so instead of pretending to know the vendor's list.
 * Smart (classifier) and Fastest (latency) are deliberately absent: they need
 * data this build does not have.
 */
export function buildTemplates(
  catalogue: CatalogueConnection[] | undefined,
  connections: ProviderConnection[] | undefined,
): GroupTemplate[] {
  const available = callable(catalogue ?? []);
  const strongestByConnection = available
    .map(connection => ({ connection, member: strongest(connection) }))
    .filter((entry): entry is { connection: CatalogueConnection; member: RouteGroupMember } => !!entry.member)
    .sort((left, right) => {
      const leftContext = left.connection.models.find(model => model.model === left.member.model)?.context_window ?? 0;
      const rightContext = right.connection.models.find(model => model.model === right.member.model)?.context_window ?? 0;
      return rightContext - leftContext;
    });

  const steady = strongestByConnection.slice(0, 3).map(entry => entry.member);
  const free = available.flatMap(connection => connection.models
    .filter(model => model.free || model.model.toLocaleLowerCase().includes('free'))
    .slice(0, 1)
    .map(model => ({ source_id: connection.id, model: model.model, weight: 1 })))
    .slice(0, 2);
  const thrifty = [...free];
  for (const entry of strongestByConnection) {
    if (thrifty.some(member => member.source_id === entry.member.source_id && member.model === entry.member.model)) continue;
    thrifty.push(entry.member);
    if (thrifty.length >= 3) break;
  }

  const subscriptionIds = new Set((connections ?? [])
    .filter(connection => connection.auth_kind === 'oauth' || connection.auth_kind === 'device')
    .map(connection => connection.id));
  const plan = strongestByConnection
    .filter(entry => subscriptionIds.has(entry.connection.id))
    .slice(0, 3)
    .map(entry => entry.member);

  // A model served by more than one connection: the strongest shared model.
  const byModel = new Map<string, RouteGroupMember[]>();
  for (const connection of available) {
    for (const model of connection.models) {
      if (model.status === 'deprecated') continue;
      const list = byModel.get(model.model) ?? [];
      list.push({ source_id: connection.id, model: model.model, weight: 1 });
      byModel.set(model.model, list);
    }
  }
  const shared = [...byModel.entries()]
    .filter(([, members]) => members.length >= 2)
    .sort((left, right) => right[1].length - left[1].length || left[0].localeCompare(right[0]))[0];
  const even = shared ? shared[1].slice(0, 4) : [];

  return [
    {
      id: 'steady', suggestedName: 'steady', nameKey: 'templateSteady',
      descKey: 'templateSteadyDesc', strategy: 'order', members: steady,
      unavailable: steady.length < 2, reasonKey: 'templateNeedTwoSources',
    },
    {
      id: 'thrifty', suggestedName: 'thrifty', nameKey: 'templateThrifty',
      descKey: 'templateThriftyDesc', strategy: 'order', members: thrifty,
      unavailable: free.length === 0 || thrifty.length < 2, reasonKey: 'templateNeedFree',
    },
    {
      id: 'plan', suggestedName: 'plan', nameKey: 'templatePlan',
      descKey: 'templatePlanDesc', strategy: 'order', members: plan,
      unavailable: plan.length < 2, reasonKey: 'templateNeedSubscription',
    },
    {
      id: 'even', suggestedName: 'even', nameKey: 'templateEven',
      descKey: 'templateEvenDesc', strategy: 'rotate', members: even,
      unavailable: even.length < 2, reasonKey: 'templateNeedSharedModel',
    },
  ];
}
