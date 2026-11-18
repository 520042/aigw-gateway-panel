import type { MessageKey, Translator } from '../i18n';
import { sanitize } from './format';
import type { AuthKind, HostBinding, LocalizedText, Plugin, PluginCategory, PluginField } from './types';

export function pluginText(text: LocalizedText | null | undefined, language: string, fallback = ''): string {
  const locale = language === 'zh' ? 'zh-CN' : 'en';
  return sanitize(text?.translations?.[locale] ?? text?.translations?.[language] ?? text?.default ?? fallback);
}

/** Only these historic IDs have defined storage semantics. Never guess other IDs. */
export function fieldBinding(field: PluginField): HostBinding | undefined {
  if (field.binding) return field.binding;
  if (field.id === 'api_key') return 'secret';
  if (field.id === 'base_url' || field.id === 'allow_private') return field.id;
  return undefined;
}
export function pluginFields(plugin: Plugin | undefined, t: Translator): PluginField[] {
  const field = (id: string, label: MessageKey, kind: PluginField['kind'], binding: HostBinding, required = false, description?: MessageKey): PluginField =>
    ({ id, label: { default: t(label) }, kind, binding, required, sensitive: binding === 'secret', description: description ? { default: t(description) } : undefined });
  const source = plugin?.source_schema?.fields;
  const auth = plugin?.auth_schema?.fields;
  return [
    ...(source?.length ? source : [field('base_url', 'baseUrl', 'url', 'base_url', true, 'urlHint'), field('allow_private', 'privateNetwork', 'boolean', 'allow_private', false, 'privateHint')]),
    ...(auth?.length ? auth : [field('api_key', 'secret', 'secret', 'secret', false, 'secretHint')]),
  ];
}
export function supportedField(field: PluginField): boolean {
  const binding = fieldBinding(field);
  if (binding === 'secret') return field.kind === 'secret' && field.sensitive;
  if (binding === 'base_url') return !field.sensitive && field.kind === 'url';
  return binding === 'allow_private' && field.kind === 'boolean' && !field.sensitive;
}
export function unsupportedFields(fields: PluginField[]): PluginField[] {
  const bindings = fields.map(fieldBinding);
  return fields.filter((field, index) => !supportedField(field) || bindings.filter(binding => binding === bindings[index]).length > 1 || fields.filter(other => other.id === field.id).length > 1);
}
export function pluginSchemaSupported(plugin: Plugin | undefined, fields: PluginField[]): boolean {
  const secret = fields.some(field => fieldBinding(field) === 'secret');
  const placement = plugin?.protocol_profile?.auth_placement ?? 'bearer';
  // A built-in adapter owns its own credential placement: `none` means "the host
  // must not add a header", not "no credential". Requiring the absence of a
  // required secret there rejected every adapter that authenticates itself
  // (COSY signing, cookie injection, compound JSON tokens…) and made them
  // unsavable from the console.
  const adapterOwnsCredential = plugin?.adapter_kind === 'builtin';
  return !unsupportedFields(fields).length && fields.some(field => fieldBinding(field) === 'base_url') &&
    (placement === 'none' && !adapterOwnsCredential
      ? !fields.some(field => fieldBinding(field) === 'secret' && field.required)
      : secret);
}
/**
 * Whether the host can actually run this plugin.
 *
 * Trust the host's own verdict (`runnable`) instead of re-deriving it from
 * `adapter_kind`. A built-in adapter is runnable precisely because its
 * implementation is compiled into the binary; filtering on the declarative kind
 * hid all twenty of them from the console, so an operator could not add a
 * client-reverse-proxy source at all.
 */
export function pluginRunnable(plugin: Plugin): boolean {
  return plugin.chat && plugin.runnable !== false;
}
export interface HostFieldValues { base_url: string; secret: string; allow_private: boolean }
/**
 * The authentication kind a profile implies, so the operator never picks it.
 *
 * `auth_kind` has two values and both are decided by facts already present: the
 * profile's credential placement, whether the schema makes a secret mandatory,
 * and — for the profiles where a secret is optional — whether one was typed.
 * Across all 38 manifests every combination occurs: placement `none` with an
 * adapter-owned secret (13), placement `none` with no secret at all (5), and
 * bearer/header/cookie/basic (20). The old selector could express none of that;
 * it only ever said "is a credential required", which the schema already says.
 *
 * The selector also contradicted the schema in both directions. `metaso` and
 * `opencode` declare an optional secret and work anonymously, so the form forced
 * `auth = none` and silently discarded a credential the operator had just typed.
 * Conversely a profile with `auth_placement = bearer` and an optional key — the
 * generic `openai-compatible` one — is how a keyless local endpoint is added, and
 * an unconditional `bearer` would make the backend demand a key it never needs.
 * So the rule has to look at the value: send a credential only when the profile
 * places one and the operator actually supplied one.
 */
export function authKindFor(plugin: Plugin | undefined, fields: PluginField[], secret: string): AuthKind {
  const placement = plugin?.protocol_profile?.auth_placement ?? 'bearer';
  const secretField = fields.find(field => fieldBinding(field) === 'secret');
  // No secret field means no credential exists to send, so nothing is attached
  // whatever the placement says. This is the anonymous-lane case.
  if (!secretField) return 'none';
  const secretRequired = secretField.required;
  // A built-in adapter places its own credential, so `none` on the profile means
  // "the host adds no header", not "no credential is involved".
  const adapterOwnsCredential = plugin?.adapter_kind === 'builtin' && secretRequired;
  if (placement === 'none' && !adapterOwnsCredential) return 'none';
  if (secretRequired) return 'bearer';
  // An optional secret is the keyless-local-endpoint case: send the credential
  // only when one was actually supplied.
  return secret.trim() ? 'bearer' : 'none';
}

/** The base URL a profile starts with, from the manifest's own default. */
export function defaultBaseUrl(plugin: Plugin | undefined): string {
  for (const field of plugin?.source_schema?.fields ?? []) {
    if (fieldBinding(field) !== 'base_url') continue;
    return field.default?.trim() ?? '';
  }
  return '';
}

/** Models a closed-list profile accepts. Empty means the operator supplies them. */
export function fixedModels(plugin: Plugin | undefined): string[] {
  const policy = plugin?.model_policy;
  if (!policy || policy.allow_custom) return [];
  return policy.models ?? [];
}
export function validatePluginFields(fields: PluginField[], values: HostFieldValues, _auth: AuthKind, retainSecret: boolean): MessageKey | null {
  if (unsupportedFields(fields).length) return 'pluginUnsupportedFields';
  const secretRequired = fields.some(field => fieldBinding(field) === 'secret' && field.required);
  // A required secret must always be supplied, whatever the placement: that
  // column only tells the host where to put the credential, and "none" exists
  // because the adapter sends it itself. An optional secret may be left blank.
  const secretMissing = !values.secret.trim() && !retainSecret;
  if (secretRequired && secretMissing) return 'sourceSecretRequired';
  // A valid destination is host-owned and required even when omitted by a schema.
  let parsed: URL;
  try { parsed = new URL(values.base_url.trim()); } catch { return 'invalidUrl'; }
  if (!['https:', 'http:'].includes(parsed.protocol) || parsed.username || parsed.password || parsed.search || parsed.hash) return 'invalidUrl';
  return null;
}

/**
 * How a source's credential has to be typed in.
 *
 * Reading all 38 manifests side by side shows four shapes that a single-line
 * password box cannot express: some sources need no credential at all, several
 * take a whole Cookie header, several take a compound JSON blob (a token plus an
 * account id, or two cookies that must travel together), and one takes a
 * key/secret pair. Pasting a JSON blob into a field labelled like a token is a
 * silent setup error, so the control changes with the shape.
 *
 * The mapping is explicit because the manifest contract has no field kind for
 * "compound credential"; inferring from description prose would break as soon as
 * someone rewords a hint.
 */
export type CredentialShape = 'none' | 'optional' | 'cookie' | 'json' | 'pair' | 'token';

/** Needs no credential: the lane is anonymous. */
const ANONYMOUS = new Set(['kilo-gateway', 'ovh-anon', 'pollinations']);
/** Works anonymously but accepts a login pair for a higher quota. */
const OPTIONAL = new Set(['metaso', 'opencode']);
/** A whole Cookie header. */
const COOKIE = new Set(['doubao', 'mimo', 'web-glm', 'yuanbao', 'kuku', 'monkeycode']);
/** A JSON blob: token plus account id, or token plus cookies. */
const JSON_BLOB = new Set(['kiro', 'web-qwen', 'cloudcode', 'joycode', 'deepseek']);
/** A key/secret pair sent as HTTP Basic. */
const PAIR = new Set(['officeace']);

export function credentialShape(pluginId: string, plugin: Plugin | undefined): CredentialShape {
  if (ANONYMOUS.has(pluginId)) return 'none';
  if (OPTIONAL.has(pluginId)) return 'optional';
  if (COOKIE.has(pluginId)) return 'cookie';
  if (JSON_BLOB.has(pluginId)) return 'json';
  if (PAIR.has(pluginId)) return 'pair';
  // Judge by the fields the form actually renders, not by the raw schema. An
  // empty schema is supplemented with a host secret field (that is what lets a
  // legacy adapter carry a key at all), so reading `auth_schema` directly said
  // "anonymous" while the form still showed a password box.
  const hasSecret = pluginFields(plugin, () => '').some(field => fieldBinding(field) === 'secret');
  return hasSecret ? 'token' : 'none';
}

/**
 * The capability lane an adapter belongs to.
 *
 * Reads the manifest's own `category` and falls back to `chat` for a payload
 * from an older build. The grouping exists so the plugins page can state what
 * the inventory actually contains: today every manifest is a chat relay, but a
 * credential refresher or an embeddings provider must not be filed under the
 * same undifferentiated heading.
 */
export function pluginCategory(plugin: Plugin): PluginCategory {
  return plugin.category ?? 'chat';
}
