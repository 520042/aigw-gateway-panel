import type { MessageKey, Translator } from '../i18n';
import { sanitize } from './format';
import type { AuthKind, HostBinding, LocalizedText, Plugin, PluginField } from './types';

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
  const hasSecret = (plugin?.auth_schema?.fields ?? []).some(field => fieldBinding(field) === 'secret');
  // A profile with no secret field is anonymous whatever its id.
  return hasSecret ? 'token' : 'none';
}
