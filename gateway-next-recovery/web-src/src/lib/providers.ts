import type { MessageKey } from '../i18n';
import type { LoginKind, Provider, ProviderGroup } from './types';
import type { SourcePreset } from '../pages/sources/SourceForm';

/**
 * Display order of the source classes.
 *
 * The three classes this project exists for come first (official key,
 * subscription relay, client relay), then two derived ones: free lanes and the
 * operator's own endpoint. A free lane is separate on purpose — filing an
 * anonymous lane under "official key" sends someone looking for a key that does
 * not exist.
 */
export const PROVIDER_GROUPS: ProviderGroup[] = ['official', 'sub', 'client', 'free', 'custom'];

export const GROUP_LABEL: Record<ProviderGroup, MessageKey> = {
  official: 'groupOfficial',
  sub: 'groupSub',
  client: 'groupClient',
  free: 'groupFree',
  custom: 'groupCustom',
};

export const GROUP_HINT: Record<ProviderGroup, MessageKey> = {
  official: 'groupOfficialHint',
  sub: 'groupSubHint',
  client: 'groupClientHint',
  free: 'groupFreeHint',
  custom: 'groupCustomHint',
};

/** Which groups start folded. Official and subscription lists are long and
 *  stable; the client and free lanes are what an operator is usually adding. */
export const GROUP_OPEN_BY_DEFAULT: Record<ProviderGroup, boolean> = {
  official: false,
  sub: false,
  client: true,
  free: true,
  custom: true,
};

export const LOGIN_LABEL: Record<LoginKind, MessageKey> = {
  one_click: 'loginOneClick',
  qr: 'loginQr',
  device: 'loginDevice',
  oauth: 'loginOauth',
  manual: 'loginManual',
  none: 'loginNone',
};

export function groupOf(provider: Provider): ProviderGroup {
  // An unknown group from a newer manifest falls back to `custom` rather than
  // disappearing: a listed platform the console cannot classify is still a
  // platform, and hiding it would look like a missing source.
  return PROVIDER_GROUPS.includes(provider.group) ? provider.group : 'custom';
}

/** Whether clicking a button can start this flow, as opposed to explaining it. */
export function loginIsDriven(login: LoginKind): boolean {
  return login === 'one_click' || login === 'qr' || login === 'device' || login === 'oauth';
}

export interface ProviderCounts {
  total: number;
  /** Sources already created from this platform. */
  linked: number;
  /** Platforms the gateway can log into by itself. */
  driven: number;
}

/** Counts for the page header. Derived from the catalogue, never guessed. */
export function providerCounts(providers: Provider[], linkedIds: Set<string>): ProviderCounts {
  return {
    total: providers.length,
    linked: providers.filter(provider => linkedIds.has(provider.id)).length,
    driven: providers.filter(provider => loginIsDriven(provider.login)).length,
  };
}

/**
 * Turn a catalogue row into a form preset.
 *
 * The form works with plain strings and must not know about localized text, so
 * the caller resolves the display name once, in the language the operator is
 * reading. A preset seeds a draft; it never becomes a source by itself.
 */
export function providerPreset(provider: Provider, language: string): SourcePreset {
  const locale = language === 'zh' ? 'zh-CN' : 'en';
  return {
    id: provider.id,
    name: provider.name.translations?.[locale] ?? provider.name.default,
    base_url: provider.base_url,
    plugin_id: provider.plugin_id,
    models: provider.models ?? [],
  };
}
