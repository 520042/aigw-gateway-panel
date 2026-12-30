import { useMutation } from '@tanstack/react-query';
import { usePreferences } from '../../components/Preferences';
import { api } from '../../lib/api';
import { sanitize } from '../../lib/format';
import { ErrorNotice } from '../../components/UI';
import { useOtlp } from '../../lib/queries';
import type { OtlpStatus } from '../../lib/types';

/**
 * The OTLP exporter's state, shown on the Activity page only when the gateway
 * has it on (GATEWAY_OTLP_ENDPOINT): an operator who did not enable it is not
 * offered a dead control. Configured, it shows what is queued/delivered/dropped
 * and one button that sends a probe span and reports the collector's verdict.
 */
export function OtlpPanel() {
  const { t } = usePreferences();
  const status = useOtlp();
  const probe = useMutation({ mutationFn: () => api.otlpTest() });
  const data: OtlpStatus | undefined = status.data;
  /**
   * A failed read is not "export is off".
   *
   * Both used to be one answer — null whenever there was no data — so a gateway
   * that could not be asked looked exactly like one with OTLP disabled, and the
   * operator never learned the difference. They are separate now: no data *and*
   * an error states the error; no data and no error stays silent (not
   * configured — offering a dead panel there is worse than showing nothing);
   * and data that says `enabled: false` also stays silent.
   */
  const failed = status.error
    ? <ErrorNotice error={status.error} retry={() => { void status.refetch(); }} />
    : null;
  if (!data) return status.error
    ? <section className="panel otlp-panel" data-testid="otlp-error">{failed}</section>
    : null;
  if (!data.enabled) return null;
  return <section className="panel otlp-panel" data-testid="otlp-panel">
    {/* An enabled exporter whose last poll failed keeps its numbers (they are
        the last reading, not a guess) and says so above them. */}
    {failed}
    <div className="section-heading">
      <h3>{t('otlp')}</h3>
      <span className="badge badge-good" data-testid="otlp-enabled">{t('otlpEnabled')}</span>
    </div>
    <div className="otlp-stats" data-testid="otlp-stats">
      <div><span className="hint">{t('otlpEndpoint')}</span><code className="mono otlp-endpoint">{sanitize(data.endpoint ?? '')}</code></div>
      <div><span className="hint">{t('otlpHeaders')}</span><span>{data.header_names.length ? data.header_names.join(', ') : '—'}</span></div>
      <div><span className="hint">{t('otlpSample')}</span><span>{data.sample_rate}</span></div>
      <div><span className="hint">{t('otlpQueued', { queued: data.queued })}</span></div>
      <div><span className="hint">{t('otlpDelivered', { delivered: data.delivered })}</span></div>
      <div><span className="hint">{t('otlpDropped', { dropped: data.dropped })}</span></div>
      <div><span className="hint">{t('otlpFailed', { failed: data.failed })}</span></div>
    </div>
    {data.last_error && <p className="hint hint-warn" data-testid="otlp-last-error">
      {t('otlpLastError')}: {sanitize(data.last_error)}
    </p>}
    <div className="group-actions">
      <button type="button" className="button button-small" data-testid="otlp-probe"
        disabled={probe.isPending} onClick={() => probe.mutate()}>{t('otlpProbe')}</button>
      {probe.data && <span className="hint" data-testid="otlp-probe-result">
        {probe.data.ok ? t('otlpProbeOk') : t('otlpProbeFail')} · {sanitize(probe.data.message)}
      </span>}
    </div>
  </section>;
}
