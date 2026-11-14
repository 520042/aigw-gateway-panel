export function sanitize(value: string): string {
  return value
    .replace(/\b(Bearer\s+)[A-Za-z0-9._~+/=-]+/gi, '$1[REDACTED]')
    .replace(/\b(?:sk-|gwk_|gw_)[A-Za-z0-9_-]{8,}/g, '[REDACTED]')
    .replace(/((?:api[_-]?key|access[_-]?token|secret|authorization|x-gateway-admin)["']?\s*[:=]\s*["']?)[^\s,"'}&]+/gi, '$1[REDACTED]')
    .replace(/(https?:\/\/)[^/\s@]+@/gi, '$1[REDACTED]@')
    .replace(/(https?:\/\/[^\s?#"']+)[?#][^\s"']*/gi, '$1?[REDACTED]')
    .replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f\u202a-\u202e\u2066-\u2069]/g, '');
}
export function numberOrUnknown(value: number | null | undefined, unknown: string): string {
  return value == null || !Number.isFinite(value) ? unknown : value.toLocaleString();
}
export function milliseconds(value: number | null | undefined, unknown: string): string {
  return value == null || !Number.isFinite(value) ? unknown : `${Math.round(value).toLocaleString()} ms`;
}
export function formatDate(value: number, language: string, unknown: string): string {
  if (!Number.isFinite(value)) return unknown;
  const date = new Date(value);
  return Number.isNaN(date.valueOf()) ? unknown : date.toLocaleString(language === 'zh' ? 'zh-CN' : 'en-US',
    { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false });
}
