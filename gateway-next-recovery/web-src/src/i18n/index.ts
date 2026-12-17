import { en, type MessageKey } from './en';
import { zh } from './zh';
import type { Language } from '../lib/preferences';
export { en, zh };
export type { MessageKey };
export type Translator = (key: MessageKey, params?: Record<string, string | number>) => string;
export function translate(language: Language, key: MessageKey, params: Record<string, string | number> = {}): string {
  // A missing key used to throw, which turned any unexpected code into a blank
  // console: the crash came from rendering a message, not from the failure being
  // reported. Falling back to the key itself keeps the page alive and makes the
  // gap visible instead of fatal.
  const text = (language === 'zh' ? zh[key] : en[key]) ?? String(key ?? '');
  return text.replace(/\{(\w+)\}/g, (match, name: string) => String(params[name] ?? match));
}
export function statusLabel(status: string, t: Translator): string {
  const keys: Record<string, MessageKey> = {
    ready: 'statusReady', verified: 'statusVerified', unverified: 'statusUnverified',
    configured: 'statusUnverified', error: 'statusError', failed: 'statusFailed', success: 'statusSuccess',
    ok: 'okState', healthy: 'okState', pending: 'statusPending', cancelled: 'statusCancelled',
    enabled: 'enabled', disabled: 'disabled', demo: 'demo', local: 'localMode', cloud: 'cloudMode',
    encrypted: 'secureState', single_node: 'singleNode', sqlite_wal: 'sqliteWal',
    windows_dpapi: 'dpapi', aes_256_gcm: 'aesGcm', aes256gcm_key_file: 'aesGcm', untested: 'statusUnverified',
    auth_error: 'authFailed', running: 'running', text_chat_only: 'textOnly',
    reachable: 'statusReachable', path_error: 'statusPathError', unreachable: 'statusUnreachable',
    active: 'statusActive', expiring: 'statusExpiring', expired: 'statusExpired', invalid: 'statusInvalid', stale: 'statusStale',
    unknown: 'statusUnknown',
    subscriptions_no_real_platform: 'subscriptionsGenericOnly', request_history_latest_200: 'recent200',
    // Retired: hooks now run in an isolated host. Kept mapped so an older
    // server's payload still renders a sentence instead of a raw code.
    plugins_descriptor_only: 'pluginRuntimeLimit',
    // Retired together with the page container: a package page does run now.
    plugin_page_and_agent_not_rendered: 'pluginPageScope',
    plugin_agent_runtime_not_executed: 'pluginAgentScope',
    plugin_routing_strategies_not_executed: 'pluginRoutingScope',
    plugin_strategies_out_of_process: 'pluginStrategyScope',
  };
  return keys[status.toLowerCase()] ? t(keys[status.toLowerCase()]) : status;
}
