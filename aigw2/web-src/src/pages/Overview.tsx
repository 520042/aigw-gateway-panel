import { useState } from 'react';
import { Kpi, Card, Note, Loading, ErrorBox, useAsync } from '../components';
import { api, type Usage, type AccountsResponse, type Health, type PlatformResponse } from '../api';

const fmt = (n: number) => Number(n || 0).toLocaleString('en-US');
const prettyKey = (k: string) => k.startsWith('custom-') ? `自定义 · ${k.slice(7, 13)}` : k;
const ms = (v: number | undefined) =>
  v == null ? '—' : v >= 1000 ? (v / 1000).toFixed(1) + 's' : Math.round(v) + 'ms';

/** 平台 × 小时健康网格响应（/api/pulse）。矩阵本身已不再渲染（见 LaneCard 的说明），
 *  但 KPI 环比仍然按小时桶求和，类型保留。 */
interface PulseRow { platform: string; cells: Array<{ bucket: number; ok: number; fail: number }> }

/** 后台任务内部名 → 人话。/api/health 的 tasks 键就是 Rust 侧的函数名，
 *  直接铺 `credits_refresh` / `warm_models` 对用户零信息量；键名留 title 供排查。 */
const TASK_CN: Record<string, string> = {
  credits_refresh: '积分快照刷新',
  custom_refresh: '自定义 API 扫描',
  daily_checkin: '每日签到',
  daily_growth: 'WB 日常任务',
  free_refresh: '公益站刷新',
  warm_models: '模型清单预热',
  history_trim: '台账裁剪',
  backup: '自动备份',
};

export function Overview({ health, platforms }: { health: Health | null; platforms: PlatformResponse | null }) {
  // 平台清单由框架层拉取一次传入（167KB，不该每次切页重取）；
  // 这里只拉轻量的账号与用量。
  const ac = useAsync<AccountsResponse>(() => api.get('/api/accounts'), []);
  const us = useAsync<Usage>(() => api.get('/api/usage'), []);
  const pulse = useAsync<{ rows: PulseRow[] }>(() => api.get('/api/pulse?hours=48'), []);

  if (ac.error || us.error) {
    return <ErrorBox message={ac.error ?? us.error ?? ''} onRetry={() => { ac.reload(); us.reload(); }} />;
  }
  if (!platforms || !ac.data || !us.data) return <Loading />;

  // ★ KPI 环比（CliRelay monitor-widgets 模式）：对 pulse 的小时桶按**北京自然日**
  //   求和，得「今日 vs 昨日」的调用量与成功率。bucketLabel 的换算口径在此复用
  //   （bucket*3600 - 8h = unix 秒），不引新端点。
  const daySum = (() => {
    const rows = pulse.data?.rows ?? [];
    const dayOf = (b: number) => new Date((b * 3600 - 8 * 3600) * 1000).toDateString();
    const today = new Date().toDateString();
    const yest = new Date(Date.now() - 86_400_000).toDateString();
    let t = 0, y = 0, tOk = 0, yOk = 0;
    for (const r of rows) {
      for (const c of r.cells) {
        const dk = dayOf(c.bucket);
        if (dk === today) { t += c.ok + c.fail; tOk += c.ok; }
        else if (dk === yest) { y += c.ok + c.fail; yOk += c.ok; }
      }
    }
    const pct = (a: number, b: number) => b > 0 ? Math.round(((a - b) / b) * 100) : null;
    const rateOf = (ok: number, all: number) => all ? Math.round((ok / all) * 100) : null;
    return {
      t, y, tRate: rateOf(tOk, t), yRate: rateOf(yOk, y),
      dReq: pct(t, y), dRate: t && y ? pct(rateOf(tOk, t) ?? 0, rateOf(yOk, y) ?? 0) : null,
    };
  })();
  const deltaTxt = (pct: number | null) =>
    pct == null ? '' : pct >= 0 ? ` ▲${pct}%` : ` ▼${Math.abs(pct)}%`;
  const deltaCls = (pct: number | null) => (pct == null ? '' : pct >= 0 ? 'c-ok' : 'c-err');

  const enabled = platforms.rows.filter((p) => p.enabled).length;
  const realReq = Math.max(0, us.data.requests - us.data.cancelled);
  const rate = realReq ? Math.round((us.data.success / realReq) * 100) : 100;
  const lat = us.data.latency ?? { p50: 0, p95: 0, samples: 0 };
  const ttfb = us.data.ttfb ?? { p50: 0, p95: 0, samples: 0 };
  const platRows = [...(us.data.byPlatform?.rows ?? [])]
    .sort((a, b) => b.requests - a.requests).slice(0, 6);
  const maxReq = Math.max(1, ...platRows.map((r) => r.requests));

  const tasks = Object.entries(health?.tasks ?? {});
  const ago = (s: number | null) => s == null ? '—' : s < 60 ? `${s}s 前` : s < 3600 ? `${Math.round(s / 60)}分前` : `${Math.round(s / 3600)}小时前`;

  return (
    <>
      <div className="grid g4 mb-3">
        <Kpi label="平台" value={`${enabled}/${platforms.total}`} hint={`启用 / 全部 spec · 可用 ${health?.platforms ?? '—'}`} />
        {/* ★ 与接入源页「账号凭据」同口径（非免密）：总览此前算的是
            /api/accounts 全部行（含免密车道的合成账号），接入源页算的是
            逐平台 accounts_n 求和 —— 同一个概念两个数，看着像有一页算错。 */}
        <Kpi label="账号"
          value={ac.data.rows.filter((r) => !r.anon).length}
          hint={`已导入 · 免密车道另计 ${ac.data.rows.filter((r) => r.anon).length} 个`} />
        <Kpi label="累计调用" value={fmt(us.data.requests)}
          hint={<>
            成功 {fmt(us.data.success)} · 失败 {fmt(us.data.failed)}
            {daySum.t != null && <span className={deltaCls(daySum.dReq)}> · 今日 {daySum.t} vs 昨日 {daySum.y}{deltaTxt(daySum.dReq)}</span>}
          </>} />
        <Kpi label="成功率" value={`${rate}%`} tone={rate >= 90 ? 'ok' : rate >= 60 ? 'warn' : 'err'}
          hint={<>
            tokens {fmt(us.data.tokensIn)} in / {fmt(us.data.tokensOut)} out
            {daySum.tRate != null && <span className={deltaCls(daySum.dRate)}> · 今日 {daySum.tRate}% vs 昨日 {daySum.yRate == null ? '—' : daySum.yRate + '%'}{deltaTxt(daySum.dRate)}</span>}
          </>} />
      </div>

      <Card title="运行状态">
        <div className="mini-grid">          <div className="mini"><b>{health?.service ?? 'aigw'} v{health?.version ?? '—'}</b><span className="pill ok">{health?.milestone ?? '—'}</span></div>
          <div className="mini"><b>存储</b><span className="pill ok">SQLite WAL</span></div>
          <div className="mini">
            <b>端点</b>
            {/* ★ 原来三个端点用 `A</code> · <code>B` 串成一行，窄列里换行时
                中间那个「·」会孤零零挂在行尾。改成一个一行；「模型路由」
                那句太长，挪到卡片底部整宽显示（见下）。 */}
            <div className="mono fs-xs">/v1/chat/completions</div>
            <div className="mono fs-xs">/v1/messages</div>
            <div className="mono fs-xs">/v1/responses</div>
          </div>
        </div>
        <div className="faint fs-xs mt-2">
          模型路由：清单匹配，或 <code>模型id@平台</code>（也可以直接在模型链里写裸模型名）
        </div>
      </Card>

      <LaneCard pulse={pulse} />

      <div className="grid g2 mt-3">
        <Card title="延迟分位">
          <div className="lat-grid">
            <div className="lat"><span className="lat-k">首字节 p50</span><span className="lat-v">{ms(ttfb.p50)}</span></div>
            <div className="lat"><span className="lat-k">首字节 p95</span><span className="lat-v">{ms(ttfb.p95)}</span></div>
            <div className="lat"><span className="lat-k">总耗时 p50</span><span className="lat-v">{ms(lat.p50)}</span></div>
            <div className="lat"><span className="lat-k">总耗时 p95</span><span className="lat-v">{ms(lat.p95)}</span></div>
          </div>
          <div className="faint small mt-2">总耗时样本 {fmt(lat.samples)} 条 · 首字节样本 {fmt(ttfb.samples)} 条</div>
        </Card>
        <Card title="平台用量排行" extra={<span className="faint small" style={{ fontWeight: 400, marginLeft: 'auto' }}>条长 = 请求数 · 右边 = 成功率</span>}>
          {platRows.length === 0 ? <div className="faint small">还没有调用记录</div> : platRows.map((r) => {
            const denom = Math.max(1, r.requests - (r.cancelled ?? 0));
            const pct = Math.round((r.success / denom) * 100);
            return (
              <div className="rk-row" key={r.key}>
                <span className="rk-name mono" title={r.key}>{prettyKey(r.key)}</span>
                <div className="rk-bar"><i style={{ width: `${Math.round((r.requests / maxReq) * 100)}%` }} /></div>
                <span className="rk-num">{fmt(r.requests)}</span>
                <span className={'pill ' + (pct >= 90 ? 'ok' : pct >= 60 ? 'warn' : 'err')}>{pct}%</span>
              </div>
            );
          })}
        </Card>
      </div>

      <Card title="后台任务" extra={<span className="faint small" style={{ fontWeight: 400, marginLeft: 'auto' }}>每天自动执行 · 签到与 WB 任务见「任务中心」</span>}>
        {tasks.length === 0 ? <div className="faint small">暂无任务记录</div> : (
          <div className="task-ledger">
            {tasks.map(([k, t]) => {
              const stale = t.last_ok_s_ago == null && t.last_err_s_ago == null;
              return (
                <div className="task-ledger-row" key={k} title={k}>
                  <span className="task-name">{TASK_CN[k] ?? k}</span>
                  <span className={t.err_runs > 0 && (t.last_ok_s_ago == null || (t.last_err_s_ago ?? 0) < t.last_ok_s_ago) ? 'c-err' : 'c-ok'}>
                    成功 {t.ok_runs} · 失败 {t.err_runs}
                  </span>
                  <span className="faint small">{stale ? '还没跑过' : ago(t.last_ok_s_ago)}</span>
                  {t.last_ok
                    ? <span className="faint small task-msg" title={t.last_ok}>{t.last_ok}</span>
                    : <span className="faint small">—</span>}
                </div>
              );
            })}
          </div>
        )}
      </Card>

      {us.data.failed > 0 && (
        <Note tone="warn">
          近 24 小时有 {fmt(us.data.failed)} 次失败（成功率 {rate}%）。先到「接入源」页筛
          「有问题」确认是哪些平台在失败；失败会按平台归因在「用量明细」里。
        </Note>
      )}
    </>
  );
}

/** 免密车道：历史与现在放同一行。
 *
 * ★ 2026-11-14：原先拆成两张卡——「健康脉冲」画 48 小时 × 每小时的色格，
 *   「实时探针」再列一遍同样这 5 条车道。实测下来每小时只有 1–3 次调用，
 *   48 格里绝大多数是空的，一整张卡只画出三四个点；两张卡还重复列同一批源。
 *   合成一行：谁 · 近 48 小时跑了多少成多少 · 现在通不通（点按钮才探）。
 *   探测消耗上游额度，不自动轮询。 */
interface ProbeRow {
  platform: string; name: string; model?: string;
  ok: boolean; ms?: number; code?: string | null;
  message?: string; reply?: string;
}
interface ProbeResp { ok: boolean; probed_at: number; results: ProbeRow[] }

function LaneCard({ pulse }: { pulse: { data: { rows: PulseRow[] } | null; error: string | null } }) {
  const [resp, setResp] = useState<ProbeResp | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState('');

  const probe = async () => {
    setBusy(true);
    setErr('');
    try {
      setResp(await api.post('/api/probe-lanes', {}) as ProbeResp);
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    } finally { setBusy(false); }
  };

  const rows = pulse.data?.rows ?? [];
  const byPlat = new Map((resp?.results ?? []).map((r) => [r.platform, r]));
  const okN = resp?.results.filter((r) => r.ok).length ?? 0;

  return (
    <Card
      title="免密车道"
      extra={<span className="faint small" style={{ fontWeight: 400, marginLeft: 'auto' }}>
        {resp
          ? `上次探测 ${new Date(resp.probed_at * 1000).toLocaleTimeString('zh-CN')} · 可用 ${okN}/${resp.results.length}`
          : '近 48 小时台账 + 当前可用性'}
      </span>}
    >
      <div className="row" style={{ alignItems: 'center' }}>
        <span className="faint fs-xs">探测会各发一次 max_tokens=16 的真实请求，消耗少量上游额度 · 不自动轮询</span>
        <button className="btn sm pri" style={{ marginLeft: 'auto' }} disabled={busy} onClick={probe}>
          {busy ? '探测中…' : '⟳ 立即探测'}
        </button>
      </div>
      {err && <Note tone="err">探测失败：{err}</Note>}
      {pulse.error ? <Note tone="err">台账加载失败：{pulse.error}</Note>
        : rows.length === 0 ? <div className="faint small mt-2">还没有免密车道的调用记录</div>
        : (
          <div className="lane-rows mt-2">
            {rows.map((r) => {
              const ok = r.cells.reduce((s, c) => s + c.ok, 0);
              const bad = r.cells.reduce((s, c) => s + c.fail, 0);
              const p = byPlat.get(r.platform);
              const tone = ok === 0 && bad === 0 ? 'mut' : bad === 0 ? 'ok' : ok === 0 ? 'err' : 'warn';
              // 「0 败」是废话；只有真失败过才报失败数。
              const stat = ok + bad === 0 ? '近 48h 无调用'
                : bad === 0 ? `近 48h ${ok + bad} 次 · 全成功`
                  : ok === 0 ? `近 48h ${bad} 次 · 全失败`
                    : `近 48h ${ok + bad} 次 · ${ok} 成 ${bad} 败`;
              return (
                <div className="lane-row" key={r.platform}>
                  <span className={'sdot ' + tone} />
                  <span className="lane-name mono">{r.platform}</span>
                  <span className="faint fs-xs" style={{ marginLeft: 'auto' }}>{stat}</span>
                  {/* 没探测过就整列不渲染：5 行「未探测」比空白更吵，按钮就在卡右上。 */}
                  {p && (
                    <span className="lane-now">
                      {p.ok
                        ? <span className="c-ok">✓ {ms(p.ms)}{p.reply ? ` · 「${p.reply.slice(0, 24)}」` : ''}</span>
                        // 上游错误动辄上百字符（「HTTP 429: ... usage limit reached. Free modes...」），
                        // 铺开会把左边的统计挤走。截到 34 字，全文进 title。
                        : <span className="c-err" title={p.message || '失败'}>✗ {(p.message || '失败').slice(0, 34)}…</span>}
                    </span>
                  )}
                </div>
              );
            })}
          </div>
        )}
    </Card>
  );
}
