import type { MessageKey } from '../i18n';
import type { LoginKind, Provider, ProviderGroup } from './types';
import type { SourcePreset } from '../pages/sources/SourceForm';

/**
 * Display order of the source classes.
 *
 * The three classes this project exists for come first (official key,
 * subscription relay, client relay). Then two derived ones that answer "what do
 * I have to do": a charity relay needs a key, a free lane needs nothing, and the
 * operator's own endpoint is last because it is not a platform at all.
 *
 * `charity` is separate from both `official` and `free` on purpose. It is not
 * official: the key is not issued by the vendor that runs the models, so quota,
 * billing and support are not contractual. It is not a free lane either: it does
 * need a credential. Merging it into either one makes that group's label false.
 */
export const PROVIDER_GROUPS: ProviderGroup[] = ['official', 'sub', 'client', 'charity', 'free', 'custom'];

export const GROUP_LABEL: Record<ProviderGroup, MessageKey> = {
  official: 'groupOfficial',
  sub: 'groupSub',
  client: 'groupClient',
  charity: 'groupCharity',
  free: 'groupFree',
  custom: 'groupCustom',
};

export const GROUP_HINT: Record<ProviderGroup, MessageKey> = {
  official: 'groupOfficialHint',
  sub: 'groupSubHint',
  client: 'groupClientHint',
  charity: 'groupCharityHint',
  free: 'groupFreeHint',
  custom: 'groupCustomHint',
};

/** Which groups start folded. Official and subscription lists are long and
 *  stable; the client and free lanes are what an operator is usually adding. */
export const GROUP_OPEN_BY_DEFAULT: Record<ProviderGroup, boolean> = {
  official: false,
  sub: false,
  client: true,
  charity: true,
  free: true,
  custom: true,
};

export const LOGIN_LABEL: Record<LoginKind, MessageKey> = {
  one_click: 'loginOneClick',
  qr: 'loginQr',
  device: 'loginDevice',
  oauth: 'loginOauth',
  password: 'loginPassword',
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
  return login === 'one_click' || login === 'qr' || login === 'device' || login === 'oauth'
    || login === 'password';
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
    // Carried so the form can decide which fields to show. Without it every
    // platform gets the same form, which is exactly what the operator objected to.
    login: provider.login,
  };
}
