import { useEffect, useState } from 'react';
import { useMutation, useQuery } from '@tanstack/react-query';
import { api } from '../../lib/api';
import { installAndEnable } from '../../lib/packageInstall';
import { Modal } from '../../components/Modal';
import { Badge, ErrorNotice, Loading } from '../../components/UI';
import { usePreferences } from '../../components/Preferences';
import { queryClient } from '../../lib/queries';
import {
  currentPluginSheet, requestPluginSheet, subscribePluginSheet,
} from '../../lib/pluginSheet';

/**
 * `magpie.openPlugin(name)`, rendered.
 *
 * The reference opens "the sheet of the npm package name over the page, with
 * Install for the reader to press; it installs nothing" until that button is
 * pressed. The sheet is mounted once in `App` so a page in a drawer and a panel
 * in a page both reach the same one; it is deliberately a sheet, not a
 * navigation — the operator keeps the page behind it.
 */
export function PluginSheetHost() {
  const [name, setName] = useState(currentPluginSheet());
  useEffect(() => subscribePluginSheet(setName), []);
  if (!name) return null;
  return <PluginSheet name={name} onClose={() => requestPluginSheet(null)} />;
}

function PluginSheet({ name, onClose }: { name: string; onClose: () => void }) {
  const { t, language } = usePreferences();
  // The sheet's query updates asynchronously after an install; until it does,
  // the sheet must not offer the same install again (that answer is 409).
  const [installedNow, setInstalledNow] = useState(false);
  const market = useQuery({ queryKey: ['plugin-market'], queryFn: () => api.market(), retry: false });
  const installed = useQuery({ queryKey: ['market-packages'], queryFn: () => api.marketPackages(), retry: false });
  const stats = useQuery({ queryKey: ['market-stats'], queryFn: () => api.marketStats(), retry: false });
  const latest = useQuery({
    queryKey: ['plugin-sheet-latest', name],
    queryFn: () => api.marketPackageLatest(name),
    retry: false,
  });
  const entry = market.data?.entries.find(item => item.package === name);
  const version = latest.data?.version ?? stats.data?.packages[name]?.version ?? null;
  const summary = entry?.summary ? (language === 'zh' ? entry.summary.zh : entry.summary.en) ?? entry.summary.zh ?? entry.summary.en : null;
  const held = installed.data?.packages.filter(item => item.package === name) ?? [];
  const heldCount = held.length + (installedNow ? 1 : 0);
  const install = useMutation({
    mutationFn: async () => {
      if (!version) throw new Error(t('pluginSheetNoVersion'));
      // An unlisted package still installs, but only through the explicit
      // `allow_unlisted` flag: the sheet said so before this was pressed.
      return installAndEnable(name, version, entry ? undefined : { allowUnlisted: true });
    },
    onSuccess: () => {
      setInstalledNow(true);
      void queryClient.invalidateQueries({ queryKey: ['market-packages'] });
      void queryClient.invalidateQueries({ queryKey: ['plugin-market'] });
      // A freshly installed page may declare panels, menus or a replaced page.
      void queryClient.invalidateQueries({ queryKey: ['plugin-panels'] });
      void queryClient.invalidateQueries({ queryKey: ['plugin-actions'] });
    },
  });

  return <Modal title={name} onClose={onClose} wide>
    <div className="modal-body stack" data-testid="plugin-sheet">
      {!summary && !entry && <p className="hint" data-testid="plugin-sheet-unlisted">{t('pluginSheetUnlisted')}</p>}
      {summary && <p>{summary}</p>}
      <div className="stack">
        <div className="badges">
          {entry && <Badge tone="neutral">{t('pluginSheetCatalogued')}</Badge>}
          {entry?.community && <Badge tone="good">{t('pluginSheetCommunity')}</Badge>}
          {version && <Badge tone="neutral">{t('pluginSheetVersion', { version })}</Badge>}
        </div>
        {latest.isError && <p className="hint hint-warn">{t('pluginSheetVersionUnknown')}</p>}
        {install.error && <ErrorNotice error={install.error} />}
        {heldCount
          ? <div className="actions" data-testid="plugin-sheet-held">
              <p className="hint">{t('pluginSheetInstalled')}</p>
              <button type="button" className="button" onClick={() => { onClose(); location.hash = 'plugins'; }}>
                {t('pluginSheetManage')}
              </button>
            </div>
          : <div className="actions">
              {!latest.data && latest.isPending ? <Loading />
                : <button type="button" className="button button-primary" data-testid="plugin-sheet-install"
                    disabled={install.isPending || !version}
                    onClick={() => install.mutate()}>
                    {t(install.isPending ? 'working' : 'pluginSheetInstall')}
                  </button>}
            </div>}
      </div>
    </div>
  </Modal>;
}
