import { api, ApiError } from './api';
import type { InstalledPackage } from './types';

/**
 * Install one exact version and make it the active one.
 *
 * A version can already be on disk without being active: it was kept for a
 * rollback, or an earlier click installed it before the list refreshed. The
 * gateway answers that case with 409 `PACKAGE_ALREADY_INSTALLED`; it is not a
 * failure of this action, because "make this version the one in use" is exactly
 * what an update or install wants. Find that copy and enable it instead.
 */
export async function installAndEnable(
  packageName: string,
  version: string,
  options?: { allowUnlisted?: boolean; spec?: string },
): Promise<InstalledPackage> {
  try {
    const pkg = options
      ? await api.installMarketPackage(packageName, version, options)
      : await api.installMarketPackage(packageName, version);
    try {
      await api.enableMarketPackage(pkg.id);
    } catch {
      // The bytes are stored; enabling can be retried from Installed.
    }
    return pkg;
  } catch (error) {
    if (!(error instanceof ApiError) || error.code !== 'PACKAGE_ALREADY_INSTALLED') {
      throw error;
    }
    const packages = await api.marketPackages();
    const existing = packages.packages.find(item => item.package === packageName && item.version === version);
    if (!existing) throw error;
    await api.enableMarketPackage(existing.id);
    return existing;
  }
}
