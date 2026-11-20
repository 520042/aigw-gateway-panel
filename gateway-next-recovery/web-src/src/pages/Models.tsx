import { useGroups, useSources } from '../lib/queries';
import { usePreferences } from '../components/Preferences';
import { PageHeading, RefreshButton } from '../components/UI';
import { ModelsAndGroups } from './models/ModelsAndGroups';
import { AccountAdmin } from './models/AccountAdmin';

/**
 * Models, the groups they belong to, and the accounts behind them.
 *
 * Three things that used to live on two pages:
 *
 *   * "protocol implementations" listed all 39 adapters as a catalogue, which
 *     answered a question nobody has while operating a gateway. The same facts are
 *     now shown inside the source they belong to;
 *   * "credentials" only refreshed and deleted accounts, and said so in its own
 *     empty state — a page whose purpose was to state that it had no purpose;
 *   * groups are new, and they are the thing an operator actually changes.
 */
export function ModelsPage() {
  const { t } = usePreferences();
  const groups = useGroups();
  const sources = useSources();
  const refresh = () => { void groups.refetch(); void sources.refetch(); };
  return <div className="page stack">
    <PageHeading title={t('modelGroups')} description={t('modelsPageDesc')}>
      <RefreshButton refresh={refresh} busy={groups.isFetching || sources.isFetching} />
    </PageHeading>
    <ModelsAndGroups />
    {/* Account renewal and deletion keep their place, folded: they are maintenance,
        not the reason the page is opened. */}
    <AccountAdmin />
  </div>;
}
