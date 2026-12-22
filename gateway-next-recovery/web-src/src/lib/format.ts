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
/**
 * The token figure shown in the activity table.
 *
 * Several upstreams report only the input/output pair and omit a total, so a
 * missing total is summed from the parts instead of being shown as unknown: the
 * counts are known, only the sum was never sent.
 */
export function usageTotal(
  usage: { input_tokens?: number | null; output_tokens?: number | null; total_tokens?: number | null } | null | undefined,
  unknown: string,
): string {
  if (!usage) return unknown;
  if (usage.total_tokens != null && Number.isFinite(usage.total_tokens)) return usage.total_tokens.toLocaleString();
  const known = [usage.input_tokens, usage.output_tokens].some(part => part != null && Number.isFinite(part));
  if (!known) return unknown;
  return ((usage.input_tokens ?? 0) + (usage.output_tokens ?? 0)).toLocaleString();
}
/**
 * US$ with two to six decimals. A request can cost a fraction of a cent, so a
 * two-decimal format would print $0.00 for real money; six decimals stop at a
 * micro-dollar, the point where the number is louder than the token counts.
 */
export function money(value: number | null | undefined, language: string, unknown: string): string {
  if (value == null || !Number.isFinite(value)) return unknown;
  return new Intl.NumberFormat(language === 'zh' ? 'zh-CN' : 'en-US', {
    style: 'currency', currency: 'USD', minimumFractionDigits: 2, maximumFractionDigits: 6,
  }).format(value);
}

/**
 * A per-million rate, without trailing noise: 3 → "3", 0.3 → "0.3",
 * 0.0642 → "0.064". Money in the six-decimal form would print "$3.000000".
 */
export function rate(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) return '—';
  if (value === 0) return '0';
  const digits = value >= 1 ? 2 : value >= 0.01 ? 3 : 4;
  return value.toFixed(digits).replace(/\.?0+$/, '');
}

export function milliseconds(value: number | null | undefined, unknown: string): string {
  return value == null || !Number.isFinite(value) ? unknown : `${Math.round(value).toLocaleString()} ms`;
}

/**
 * Decode speed of one request: output tokens per second of the time actually
 * spent decoding (`duration_ms - ttfb_ms`; the whole duration when the upstream
 * reported no first-token time). Null when there is nothing honest to divide:
 * no output count, or zero milliseconds — a rate over zero time is not
 * "0 tok/s", so the caller shows its unknown placeholder.
 */
export function outputSpeed(record: {
  duration_ms: number;
  ttfb_ms: number | null;
  usage?: { output_tokens?: number | null } | null;
}): number | null {
  const tokens = record.usage?.output_tokens;
  if (tokens == null || !Number.isFinite(tokens) || tokens <= 0) return null;
  const decode = record.duration_ms - (record.ttfb_ms ?? 0);
  if (!(decode > 0)) return null;
  return tokens / (decode / 1000);
}

/** One decimal: inputs are whole tokens and whole milliseconds. */
export function speedText(value: number | null, unknown: string): string {
  return value == null || !Number.isFinite(value) ? unknown : `${value.toFixed(1)} tok/s`;
}
export function formatDate(value: number, language: string, unknown: string): string {
  if (!Number.isFinite(value)) return unknown;
  const date = new Date(value);
  return Number.isNaN(date.valueOf()) ? unknown : date.toLocaleString(language === 'zh' ? 'zh-CN' : 'en-US',
    { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false });
}
