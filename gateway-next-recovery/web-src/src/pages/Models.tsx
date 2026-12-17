import { queryClient, useGroups, useProviderConnections } from '../lib/queries';
import { usePreferences } from '../components/Preferences';
import { PageHeading, RefreshButton } from '../components/UI';
import { ConnectionModelsAndGroups } from './models/ConnectionModelsAndGroups';

/**
 * Models and their routing groups — nothing else.
 *
 * The catalogue is the union of configured Provider connections; retired
 * sources are not read here and cannot reappear through a group.
 */
export function ModelsPage() {
  const { t } = usePreferences();
  const groups = useGroups();
  const connections = useProviderConnections();
  const refresh = () => {
    void groups.refetch();
    void connections.refetch();
    void queryClient.invalidateQueries({ queryKey: ['model-catalogue'] });
  };
  return <div className="page stack">
    <PageHeading title={t('modelGroups')} description={t('modelsPageDesc')}>
      <RefreshButton refresh={refresh} busy={groups.isFetching || connections.isFetching} />
    </PageHeading>
    <ConnectionModelsAndGroups />
  </div>;
}
