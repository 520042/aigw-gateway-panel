import { describe, expect, it } from 'vitest';
import { outputSpeed, speedText } from '../src/lib/format';

/** Decode speed is over `duration - ttfb`: the prompt phase is not generation. */
describe('outputSpeed', () => {
  it('measures tokens per second of decode time, excluding the first-token wait', () => {
    // 50 tokens over 1000 - 500 = 500 ms -> 100 tok/s.
    expect(outputSpeed({ duration_ms: 1000, ttfb_ms: 500, usage: { output_tokens: 50 } })).toBe(100);
    // No first-token time reported: the whole duration is the only honest denominator.
    expect(outputSpeed({ duration_ms: 1000, ttfb_ms: null, usage: { output_tokens: 80 } })).toBe(80);
  });

  it('returns null when there is nothing honest to divide', () => {
    expect(outputSpeed({ duration_ms: 1000, ttfb_ms: 100, usage: {} })).toBeNull();
    expect(outputSpeed({ duration_ms: 1000, ttfb_ms: 100, usage: { output_tokens: 0 } })).toBeNull();
    // Zero decode time (instant answer): not "0 tok/s".
    expect(outputSpeed({ duration_ms: 500, ttfb_ms: 500, usage: { output_tokens: 5 } })).toBeNull();
    // A clock that runs backwards must not yield a negative rate.
    expect(outputSpeed({ duration_ms: 400, ttfb_ms: 900, usage: { output_tokens: 5 } })).toBeNull();
  });

  it('formats to one decimal with the unit, and unknown keeps the placeholder', () => {
    expect(speedText(100, 'unknown')).toBe('100.0 tok/s');
    expect(speedText(12.3456, 'unknown')).toBe('12.3 tok/s');
    expect(speedText(null, 'unknown')).toBe('unknown');
  });
});
