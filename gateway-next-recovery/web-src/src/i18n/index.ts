import { en, type MessageKey } from './en';
import { zh } from './zh';
import type { Language } from '../lib/preferences';
export { en, zh };
export type { MessageKey };
export type Translator = (key: MessageKey, params?: Record<string, string | number>) => string;
export function translate(language: Language, key: MessageKey, params: Record<string, string | number> = {}): string {
  return (language === 'zh' ? zh[key] : en[key]).replace(/\{(\w+)\}/g, (match, name: string) => String(params[name] ?? match));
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
    active: 'statusActive', expiring: 'statusExpiring', expired: 'statusExpired', invalid: 'statusInvalid',
    unknown: 'statusUnknown',
    subscriptions_no_real_platform: 'subscriptionsGenericOnly', request_history_latest_200: 'recent200',
    plugins_descriptor_only: 'pluginRuntimeLimit',
  };
  return keys[status.toLowerCase()] ? t(keys[status.toLowerCase()]) : status;
}
