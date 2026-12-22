import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Activity, Gauge, Users } from 'lucide-react';
import type { Insights, ModelLoad } from '../../lib/types';
import { api } from '../../lib/api';
import { usePreferences } from '../../components/Preferences';
import { Badge, EmptyState, ErrorNotice, Loading } from '../../components/UI';
import { formatDate, milliseconds, money, sanitize, speedText } from '../../lib/format';
import { CoverageNotice, statusTone } from './insightsBase';

/** How many models the occupancy panel lists before offering the rest. */
const MODEL_ROWS = 6;

/**
 * What the gateway is doing right now, per model.
 *
 * Two numbers per model, and the difference between them is the point:
 *
 *   * `in_flight` comes from the process, not the table. A request that is still
 *     running has no record yet, so a table-derived figure would show zero at the
 *     exact moment the gateway is busiest.
 *   * `peak_in_flight` is the highest concurrency this process has seen. It is
 *     *not* a capacity: the gateway imposes no per-model limit, so showing "2/10"
 *     * would invent a denominator. A measured peak is an honest reference.
 */
export function OccupancyPanel({ data, error, pending, onRetry }: {
  data: Insights | undefined;
  error: unknown;
  pending: boolean;
  onRetry: () => void;
}) {
  const { t, language } = usePreferences();
  const models = data?.models ?? [];
  const busiest = models.reduce((max, model) => Math.max(max, model.peak_in_flight), 0);
  // The list is ranked by activity, so the tail is the least interesting part of
  // the page. Rendering every model pushed the left column to 1590px against a
  // 830px right column and left a screen of empty space beside the panel; the
  // ones that matter are the running ones and the busiest.
  const [expanded, setExpanded] = useState(false);
  const shown = expanded ? models : models.slice(0, MODEL_ROWS);
  return <section className="panel" data-testid="occupancy-panel">
    <div className="section-heading section-heading-tight">
      <div>
        <h2><Gauge size={18} />{t('occupancyTitle')}
          {/* The running count answers the panel's own title, so it sits against
              it. Pushed to the far edge of a 1100px card it read as a separate,
              unrelated number. */}
          {data && <Badge tone={models.some(model => model.in_flight > 0) ? 'good' : 'neutral'}>
            {t('occupancyRunning', { count: models.reduce((sum, model) => sum + model.in_flight, 0) })}
          </Badge>}
        </h2>
        <p className="hint">{t('occupancyHint')}</p>
      </div>
    </div>
    {error ? <ErrorNotice error={error} retry={onRetry} />
      : !data && pending ? <Loading />
        : !models.length ? <EmptyState title={t('occupancyEmpty')} description={t('occupancyEmptyDesc')} />
          : <>
            {data && <CoverageNotice complete={data.coverage.complete} rows={data.coverage.rows} since={data.window.since} />}
            <div className="occupancy-list" role="list">
              {shown.map(model => <ModelRow key={model.model} model={model} busiest={busiest} />)}
            </div>
            {models.length > shown.length && <div className="occupancy-more">
              <button className="button button-small" data-testid="occupancy-show-all" onClick={() => setExpanded(true)}>
                {t('occupancyShowAll', { hidden: models.length - shown.length, total: models.length })}
              </button>
            </div>}
            {data && <p className="hint occupancy-footnote">{t('occupancyWindowNote', {
              rows: data.coverage.rows,
              time: formatDate(data.window.since, language, t('unknown')),
            })}</p>}
            {/* Cache hit is shown only when a source reported one: rendering
                "0%" for silence would accuse the upstreams of missing a cache
                they never described. The numbers behind the rate ride along so
                it can be checked rather than trusted. */}
            {data && data.totals.output_tps != null && <p className="hint occupancy-footnote" data-testid="speed-summary">
              {t('outputSpeedSummary', { tps: speedText(data.totals.output_tps, '—') })}
            </p>}
            {data && data.totals.cache_hit_rate != null && <p className="hint occupancy-footnote" data-testid="cache-summary">
              {t('cacheHitSummary', {
                rate: Math.round(data.totals.cache_hit_rate * 100),
                read: data.totals.cache_read_tokens.toLocaleString(),
                prompt: data.totals.prompt_tokens.toLocaleString(),
              })}
            </p>}
          </>}
    {/* Outside the list on purpose: with no calls yet the panel shows an empty
        state, and that is exactly when prices have to be imported. */}
    {data && <PriceLine totals={data.totals} />}
  </section>;
}

function ModelRow({ model, busiest }: { model: ModelLoad; busiest: number }) {
  const { t, language } = usePreferences();
  const finished = model.succeeded + model.failed + model.cancelled;
  const successRate = finished ? Math.round((model.succeeded / finished) * 100) : null;
  // The bar is scaled to the busiest model's *peak*, not to an invented capacity.
  const fill = busiest > 0 ? Math.max(0, Math.min(1, model.peak_in_flight / busiest)) : 0;
  return <div className="occupancy-row" role="listitem" data-testid={`occupancy-${model.model}`}>
    <div className="occupancy-identity">
      <strong className="mono">{sanitize(model.model)}</strong>
      <span className="hint">
        {model.calls
          ? t('occupancyCalls', { count: model.calls })
          : t('occupancyNoFinished')}
      </span>
    </div>
    <div className="occupancy-meter" aria-hidden="true">
      <span className="occupancy-meter-fill" style={{ width: `${fill * 100}%` }} data-live={model.in_flight > 0 ? 'true' : 'false'} />
      {/* The live count sits at its own position on the same scale, so reading the
          bar and the number never tells two different stories. */}
      {busiest > 0 && model.in_flight > 0 && <span
        className="occupancy-meter-now"
        style={{ left: `${Math.min(100, (model.in_flight / busiest) * 100)}%` }}
      />}
    </div>
    <dl className="occupancy-stats">
      <div className="occupancy-now"><dt>{t('occupancyLive')}</dt><dd data-testid={`occupancy-live-${model.model}`}>{model.in_flight}</dd></div>
      <div className="occupancy-now"><dt>{t('occupancyPeak')}</dt><dd>{model.peak_in_flight}</dd></div>
      <div><dt>{t('occupancyAverage')}</dt><dd>{model.calls ? milliseconds(model.average_ms, t('unknown')) : '—'}</dd></div>
      <div><dt>{t('occupancySlowest')}</dt><dd>{model.calls ? milliseconds(model.slowest_ms, t('unknown')) : '—'}</dd></div>
      <div><dt>{t('occupancyOutputSpeed')}</dt>
        <dd data-testid={`occupancy-speed-${model.model}`}>{speedText(model.output_tps, '—')}</dd></div>
      <div><dt>{t('occupancyContext')}</dt>
        <dd data-testid={`occupancy-context-${model.model}`}
          title={model.context_window == null ? undefined : t('occupancyContextDetail', {
            used: model.largest_prompt.toLocaleString(), window: model.context_window.toLocaleString(),
          })}>
          {model.context_used_pct == null ? '—' : `${model.context_used_pct.toFixed(1)}%`}
        </dd></div>
      <div><dt>{t('occupancySuccess')}</dt><dd>{successRate == null ? '—' : `${successRate}%`}</dd></div>
      {/* Only when at least one call had a price: a dash would read as "$0.00". */}
      {model.priced_calls > 0 && <div><dt>{t('occupancyCost')}</dt>
        <dd data-testid={`occupancy-cost-${model.model}`}>{money(model.cost_usd, language, t('unknown'))}</dd></div>}
    </dl>
    {model.last_at > 0 && <p className="hint occupancy-last">
      {t('occupancyLast', { time: formatDate(model.last_at, language, t('unknown')) })}
    </p>}
  </div>;
}

/**
 * Money for the window, and the one place that can import prices.
 *
 * Three states, deliberately distinct: calls were priced (a number), prices are
 * loaded but no call used one (a sentence, not $0.00), and no prices at all (the
 * import button). A sum over an unpriced window would be a confident zero.
 */
function PriceLine({ totals }: { totals: Insights['totals'] }) {
  const { t, language } = usePreferences();
  const client = useQueryClient();
  const summary = useQuery({ queryKey: ['price-summary'], queryFn: () => api.priceSummary(), retry: false });
  // After a successful import the snapshot has rows, so the way in goes away and
  // the confirmation takes its place.
  const refresh = useMutation({
    mutationFn: () => api.refreshPrices(),
    onSuccess: () => { void client.invalidateQueries({ queryKey: ['price-summary'] }); },
  });
  const rows = summary.data?.rows ?? 0;
  const imported = refresh.isSuccess
    ? <p className="hint" data-testid="price-imported">{t('priceImported', { rows: refresh.data.rows })}</p>
    : null;
  const cost = totals.priced_calls > 0
    ? <p className="hint occupancy-footnote" data-testid="cost-summary">{t('costSummary', {
        amount: money(totals.cost_usd, language, t('unknown')),
        priced: totals.priced_calls,
        calls: totals.calls,
      })}</p>
    : rows > 0
      ? <p className="hint occupancy-footnote" data-testid="cost-summary">{t('costWindowNone')}</p>
      : null;
  // The import entry depends on the *snapshot*, not on this window: a catalogue
  // price can make one call priced while the public list is still missing, and
  // the operator still needs the way in.
  const importEntry = rows > 0 ? null : <div className="price-import" data-testid="price-import">
    {/* Two different sentences: with a catalogue price already in use, "cost
        cannot be computed" would contradict the number right above it. */}
    <p className="hint">{totals.priced_calls > 0 ? t('costNoSnapshot') : t('costNoPrices')}</p>
    <button type="button" className="button button-small" disabled={refresh.isPending} onClick={() => refresh.mutate()}>
      {refresh.isPending ? t('priceImporting') : t('priceImport')}
    </button>
    {refresh.isError && <p className="hint" data-testid="price-import-failed">
      {t('priceImportFailed', { code: (refresh.error as { code?: string })?.code ?? t('unknown') })}
    </p>}
  </div>;
  if (!cost && !importEntry && !imported) return null;
  return <>{cost}{importEntry}{imported}</>;
}

/**
 * Who is calling the gateway, by the `X-Magpie-Agent` label.
 *
 * The panel exists to make a multi-agent setup legible: several clients sharing
 * one gateway is the normal case, and without this the page can only say "some
 * traffic happened". Unnamed traffic gets its own row so the breakdown adds up
 * to the totals on the same page; when *nothing* is named there is no
 * comparison to draw, and the panel says so in one line instead of one grey row.
 *
 * It renders nothing at all for an empty window: an empty panel would claim the
 * feature is broken rather than quiet.
 */
export function AgentPanel({ data, error, pending, onRetry }: {
  data: Insights | undefined;
  error: unknown;
  pending: boolean;
  onRetry: () => void;
}) {
  const { t, language } = usePreferences();
  if (!data && !pending && !error) return null;
  const agents = data?.agents ?? [];
  if (data && !agents.length) return null;
  const named = agents.some(agent => agent.agent != null);
  return <section className="panel" data-testid="agent-panel">
    <div className="section-heading">
      <div>
        <h2><Users size={18} />{t('agentUsageTitle')}</h2>
        <p className="hint">{t('agentUsageHint')}</p>
      </div>
      {data && named && <Badge tone="neutral">{agents.filter(agent => agent.agent).length}</Badge>}
    </div>
    {error ? <ErrorNotice error={error} retry={onRetry} />
      : !data && pending ? <Loading />
        : !named ? <p className="hint" data-testid="agent-unnamed-only">{t('agentUnnamedOnly')}</p>
          : <ul className="agent-list">
            {agents.map(agent => <li className="agent-row" key={agent.agent ?? 'unnamed'} data-testid={`agent-${agent.agent ?? 'unnamed'}`}>
              <span className={agent.agent ? 'mono agent-name' : 'agent-name muted'}>{agent.agent ? sanitize(agent.agent) : t('agentUnnamed')}</span>
              <span className="hint">{t('occupancyCalls', { count: agent.calls })}</span>
              {agent.failed > 0 && <Badge tone="bad">{t('agentFailed', { count: agent.failed })}</Badge>}
              <span className="hint">{t('agentTokens', { count: (agent.input_tokens + agent.output_tokens).toLocaleString() })}</span>
              {/* Only when this caller had priced calls: a dash would read as a
                  free caller rather than an unpriced one. */}
              {agent.priced_calls > 0 && <span className="hint" data-testid={`agent-cost-${agent.agent ?? 'unnamed'}`}>
                {t('agentCost', { amount: money(agent.cost_usd, language, t('unknown')) })}
              </span>}
            </li>)}
          </ul>}
  </section>;
}

/**
 * The last N calls as a strip of bars: one bar per call, height by duration,
 * colour by outcome.
 *
 * This is deliberately not a table. The overview used to render the same
 * `ActivityTable` as the history page, which made a page whose job is "what is
 * happening" into a second copy of "what happened, one row at a time". A strip
 * answers "is something getting slow or failing" at a glance; the history page
 * still answers "what exactly happened to request X".
 */
export function PipelinePanel({ data, error, pending, onRetry }: {
  data: Insights | undefined;
  error: unknown;
  pending: boolean;
  onRetry: () => void;
}) {
  const { t, language } = usePreferences();
  const calls = data?.calls ?? [];
  const slowest = calls.reduce((max, call) => Math.max(max, call.duration_ms), 0);
  return <section className="panel" data-testid="pipeline-panel">
    <div className="section-heading">
      <div><h2><Activity size={18} />{t('pipelineTitle')}</h2><p className="hint">{t('pipelineHint')}</p></div>
      {data && <Badge tone="neutral">{t('pipelineShown', { shown: calls.length, total: data.totals.calls })}</Badge>}
    </div>
    {error ? <ErrorNotice error={error} retry={onRetry} />
      : !data && pending ? <Loading />
        : !calls.length ? <EmptyState title={t('pipelineEmpty')} description={t('pipelineEmptyDesc')} />
          : <>
            {/* With enough calls the bars switch from fixed marks to a dense strip
                (`data-count="many"`); a handful stays a handful of marks and does
                not pretend to fill the frame. */}
            <div className="pipeline-strip" role="img" data-count={calls.length >= 24 ? 'many' : 'few'}
              aria-label={t('pipelineAria', { count: calls.length })}>
              {/* Oldest on the left, newest on the right: reading order matches
                  the direction time runs, so a worsening trend visibly rises or
                  reddens toward the right. */}
              {[...calls].reverse().map(call => <div
                key={`${call.created_at}-${call.model}-${call.status_code}`}
                className={`pipeline-bar tone-${statusTone(call.status)}`}
                data-testid="pipeline-bar"
                style={{ height: `${Math.max(6, Math.round((call.duration_ms / (slowest || 1)) * 100))}%` }}
                title={`${call.model} · ${call.duration_ms} ms · ${call.status}`}
              />)}
            </div>
            <div className="pipeline-legend">
              <span className="hint">{t('pipelineLegendFast')}</span>
              <span className="hint">{t('pipelineLegendSlow', { slowest: milliseconds(slowest, t('unknown')) })}</span>
            </div>
            <div className="pipeline-recent" role="list">
              {calls.slice(0, 6).map(call => <div className="pipeline-call" role="listitem" key={`row-${call.created_at}-${call.model}-${call.status_code}`}>
                <span className={`pipeline-dot tone-${statusTone(call.status)}`} aria-hidden="true" />
                <strong className="mono">{sanitize(call.model)}</strong>
                {/* The time is what turns six similar rows into a sequence: without
                    it, six calls to the same model read as one duplicated row. */}
                <span className="hint pipeline-when">{formatDate(call.created_at, language, t('unknown'))}</span>
                <span className="hint">{milliseconds(call.duration_ms, t('unknown'))}</span>
                <span className={`pipeline-status tone-${statusTone(call.status)}`}>{call.status_code}</span>
              </div>)}
            </div>
          </>}
  </section>;
}
