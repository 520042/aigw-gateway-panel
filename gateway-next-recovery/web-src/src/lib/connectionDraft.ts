import type { LoginMethod, Provider, ProviderConnection, ProviderConnectionInput } from './types';

/** Capabilities a new connection may use without the operator ticking each one. */
export const DEFAULT_CAPABILITIES = ['chat', 'models', 'stream'] as const;
/** Custom endpoints are chat surfaces; tools are part of the OpenAI/Anthropic wire. */
export const CUSTOM_CAPABILITIES = ['chat', 'models', 'stream', 'tools'] as const;

export type CustomProtocol = 'openai' | 'anthropic';

/** Provider display name in the console language. */
export function providerName(provider: Provider, language: string): string {
  const locale = language === 'zh' ? 'zh-CN' : 'en';
  return provider.name.translations?.[locale] ?? provider.name.default;
}

/** "api.example.com:8443" — the readable name for an endpoint. */
export function nameFromEndpoint(raw: string): string {
  const value = raw.trim();
  if (!value) return 'custom-endpoint';
  try {
    const url = new URL(value.includes('://') ? value : `https://${value}`);
    const host = url.hostname.replace(/^www\./i, '');
    const defaultPort = (url.protocol === 'https:' && url.port === '443')
      || (url.protocol === 'http:' && url.port === '80');
    return url.port && !defaultPort ? `${host}:${url.port}` : host;
  } catch {
    return value;
  }
}

/** A stable provider id derived from the endpoint host, never typed by the operator. */
export function providerIdFromEndpoint(raw: string): string {
  const name = nameFromEndpoint(raw).split(':')[0].toLocaleLowerCase();
  let id = name
    .replace(/^www\./, '')
    .replace(/[^a-z0-9._-]+/g, '-')
    .replace(/-+/g, '-')
    .replace(/^[-._]+|[-._]+$/g, '')
    .slice(0, 64)
    .replace(/[-._]+$/g, '');
  if (!id || !/^[a-z0-9]/.test(id)) id = `custom-${id || 'endpoint'}`.slice(0, 64);
  return id;
}

/** Connection auth metadata for one login method. */
export function authKindFor(kind: string | null | undefined): ProviderConnection['auth_kind'] {
  switch (kind) {
    case 'device': return 'device';
    case 'manual': return 'api_key';
    case 'none': return 'none';
    case 'oauth':
    case 'qr':
    case 'one_click':
      return 'oauth';
    // A platform-specific password/PAT flow still ends in a stored account, not
    // in a hand-entered API key.
    default: return kind ? 'oauth' : 'none';
  }
}

/** The catalogue row pre-fills every engineering field; the operator only authenticates. */
export function providerDraft(
  provider: Provider,
  language: string,
  method?: LoginMethod | null,
  secret?: string,
): ProviderConnectionInput {
  const auth_kind = authKindFor(method?.kind ?? provider.login);
  return {
    provider_id: provider.id,
    display_name: providerName(provider, language),
    site: null,
    implementation_kind: 'first_party',
    implementation_id: provider.plugin_id || 'openai-compatible',
    base_url: provider.base_url || null,
    allow_private: false,
    auth_kind,
    credential_ref: null,
    secret: auth_kind === 'api_key' ? (secret ?? null) : null,
    capabilities: [...DEFAULT_CAPABILITIES],
    enabled: true,
  };
}

/** R4 custom endpoint: protocol + endpoint + API key, everything else derived. */
export function customDraft(protocol: CustomProtocol, endpoint: string, secret: string, models: string[] = []): ProviderConnectionInput {
  return {
    provider_id: providerIdFromEndpoint(endpoint),
    display_name: nameFromEndpoint(endpoint),
    site: null,
    implementation_kind: 'first_party',
    implementation_id: protocol === 'anthropic' ? 'anthropic' : 'openai-compatible',
    base_url: endpoint.trim().replace(/\/+$/, ''),
    allow_private: false,
    auth_kind: 'api_key',
    credential_ref: null,
    secret: secret || null,
    capabilities: [...CUSTOM_CAPABILITIES],
    enabled: true,
    // A vendor with no `/models` (Cloudflare's OpenAI-compatible path answers
    // 405) would otherwise have an empty catalogue and no way to call it.
    ...(models.length ? { models } : {}),
  };
}
