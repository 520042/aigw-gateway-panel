import type { MessageKey } from '../i18n';
import type { LoginKind, LoginMethod, Provider, ProviderGroup } from './types';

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

/**
 * The methods this provider actually offers, with the host's availability.
 *
 * Older payloads have no `methods`; they normalize to the single legacy `login`.
 * A method the manifest declares but the host cannot start stays `available:
 * false`, so the UI can omit it rather than render a button that always fails.
 */
export function providerMethods(provider: Provider): LoginMethod[] {
  if (provider.methods?.length) return provider.methods;
  const params = provider.login_params ?? null;
  const available = provider.login === 'manual' || provider.login === 'none'
    || (provider.login !== 'one_click' && params !== null);
  return [{ id: provider.login, kind: provider.login, label: null, params, available }];
}

/**
 * A community package names its providers by the plugin's own ids, which are not
 * always this catalogue's ids. opencode-qoder-auth declares `qoder`/`qwenwork`
 * where the catalogue carries `apk-qoder`/`apk-qwenwork` (the `apk-` prefix is this
 * repo's classification, not the plugin's). The map is explicit and per-package:
 * guessing by prefix would attribute a login to the wrong platform.
 */
const PACKAGE_PROVIDER_ALIASES: Record<string, Record<string, string>> = {
  '@magpie-community/opencode-qoder-auth': {
    qoder: 'apk-qoder',
    qwenwork: 'apk-qwenwork',
  },
};

/**
 * Every catalogue provider a package serves, each with the sign-in methods the
 * host can actually start. A package can ship several providers (opencode-qoder-auth
 * ships five), each a separate subscription with its own login — so this returns
 * one entry per provider × method, not a single first match.
 */
export function packageLoginEntries(
  providerIds: string[],
  packageName: string,
  catalogue: Provider[],
): { provider: Provider; method: LoginMethod }[] {
  const aliases = PACKAGE_PROVIDER_ALIASES[packageName] ?? {};
  const wanted = new Set(providerIds.flatMap(id => [id, aliases[id] ?? id]));
  const out: { provider: Provider; method: LoginMethod }[] = [];
  for (const provider of catalogue) {
    if (!wanted.has(provider.id)) continue;
    for (const method of providerMethods(provider)) {
      if (method.available && method.kind !== 'manual' && method.kind !== 'none') {
        out.push({ provider, method });
      }
    }
  }
  return out;
}

/** One input a live factory declared (magpie's `prompts`). */
export interface RuntimePrompt {
  key: string;
  kind: 'text' | 'password';
  message: string;
  placeholder: string;
  options?: { label: string; value: string; hint?: string }[];
}

/** One method as the live factory declared it (not the catalogue's projection). */
export interface RuntimeMethod {
  type: 'api' | 'oauth';
  label: string;
  prompts?: RuntimePrompt[];
}

/** A provider as the runtime enumerator read it from a live factory. */
export interface RuntimeProvider {
  id: string;
  name: string;
  export: string;
  methods: RuntimeMethod[];
}

const RUNTIME_ID_ALIASES: Record<string, string> = { qoder: 'apk-qoder', qwenwork: 'apk-qwenwork' };

/**
 * Turn the runtime enumeration into login entries, resolving each runtime
 * provider id to a catalogue provider so the click starts a flow this build can
 * actually drive. A runtime provider with no catalogue match is still returned
 * (with `provider: null`) so the UI can show its methods honestly rather than
 * hide them — that is the magpie behaviour the operator asked for.
 */
export function runtimeLoginEntries(
  runtime: RuntimeProvider[],
  catalogue: Provider[],
): {
  provider: Provider | null;
  runtimeId: string;
  runtimeName?: string;
  method: LoginMethod;
  /** The method exactly as the package declared it (needed for package sign-in). */
  runtimeMethod?: RuntimeMethod;
  /** Position in the package's filtered method list, stable across calls. */
  methodIndex?: number;
}[] {
  const out: {
    provider: Provider | null;
    runtimeId: string;
    runtimeName?: string;
    method: LoginMethod;
    runtimeMethod?: RuntimeMethod;
    methodIndex?: number;
  }[] = [];
  for (const rp of runtime) {
    const catalogueId = RUNTIME_ID_ALIASES[rp.id] ?? rp.id;
    const provider = catalogue.find(p => p.id === catalogueId) ?? null;
    const specMethods = provider ? providerMethods(provider) : [];
    rp.methods.forEach((m, methodIndex) => {
      const prompts = m.prompts ?? [];
      const hasPassword = prompts.some(p => p.kind === 'password');
      const textKey = prompts.find(p => p.kind === 'text')?.key;
      // Map by structure, not label (runtime labels are English, the catalogue's
      // are localized): a password prompt with no text input is the plain PAT;
      // a text input names the enterprise host rule (vpc / dedicated / domain).
      let specId: string | null = null;
      if (m.type === 'api') specId = specMethods.find(x => x.kind === 'password')?.id ?? null;
      else if (hasPassword && !textKey) specId = 'pat';
      else if (textKey === 'vpc') specId = 'vpc';
      else if (textKey === 'dedicated') specId = 'dedicated';
      else if (textKey) specId = 'device';
      else specId = 'device';
      const spec = specMethods.find(x => x.id === specId) ?? null;
      const method: LoginMethod = spec ?? {
        id: specId ?? m.label, kind: m.type === 'api' ? 'password' : 'device',
        label: { default: m.label }, available: false,
        prompts: prompts.map(p => ({ key: p.key, kind: p.kind === 'password' ? 'password' : 'text', label: { default: p.message || p.key }, placeholder: p.placeholder })),
      };
      out.push({ provider, runtimeId: rp.id, runtimeName: rp.name, method, runtimeMethod: m, methodIndex });
    });
  }
  return out;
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
    driven: providers.filter(provider => providerMethods(provider)
      .some(method => method.available && method.kind !== 'manual' && method.kind !== 'none'
        && loginIsDriven(method.kind))).length,
  };
}

