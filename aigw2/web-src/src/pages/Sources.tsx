import { useEffect, useMemo, useRef, useState } from 'react';
import { Card, Pill, Note, Loading, ErrorBox, Empty, useAsync } from '../components';
import { api, type Account, type Platform, type PlatformResponse } from '../api';

/** 接入能力表：与旧版 ACCESS 同口径，但作为纯数据放在框架层，界面从它派生。 */
const ACCESS: Record<string, { kind: 'one_click' | 'qr' | 'device' | 'oauth'; way: string }> = {
  'apk-orcaterm': { kind: 'one_click', way: 'OrcaTerm 桌面端' },
  'web-monkeycode': { kind: 'one_click', way: 'MonkeyCode 客户端' },
  'apk-doubao': { kind: 'qr', way: '抖音/豆包 App 扫码' },
  'apk-kuku': { kind: 'qr', way: '百度 App 扫码' },
  'apk-raccoon': { kind: 'qr', way: '商汤小浣熊扫码' },
  'apk-loomy': { kind: 'qr', way: '讯飞 Loomy 扫码' },
  'apk-metaso': { kind: 'qr', way: '秘塔扫码' },
  'web-glm': { kind: 'qr', way: '智谱清言微信扫码' },
  minimax: { kind: 'device', way: '设备码授权' },
  cline: { kind: 'device', way: '设备码授权' },
  'sub-meta': { kind: 'device', way: '设备码授权' },
  codearts: { kind: 'device', way: '华为云跳转 / AK-SK' },
  'wb-gateway': { kind: 'device', way: 'WorkBuddy 设备授权' },
  'wb-gateway-intl': { kind: 'device', way: 'WorkBuddy 设备授权' },
  'apk-qoder': { kind: 'device', way: 'Qoder 跳转回调' },
  'web-qoder': { kind: 'device', way: 'Qoder 跳转回调' },
  'apk-trae': { kind: 'device', way: 'Trae 跳转回调' },
  'web-trae': { kind: 'device', way: 'Trae 跳转回调' },
  lobster: { kind: 'device', way: 'Lobster OAuth' },
  'sub-grok': { kind: 'device', way: 'OAuth 跳转' },
  'sub-codex': { kind: 'oauth', way: 'Codex 跳转登录' },
  'sub-claude': { kind: 'oauth', way: 'Claude 跳转登录' },
  'sub-antigravity': { kind: 'oauth', way: 'Google 跳转登录' },
  'sub-devin': { kind: 'oauth', way: 'Devin 跳转登录' },
  'apk-accio': { kind: 'oauth', way: '阿里 Phoenix 跳转登录' },
  'apk-accio-cn': { kind: 'oauth', way: '阿里 Phoenix 跳转登录' },
};
const LABEL: Record<string, string> = {
  one_click: '一键导入', qr: '扫码', device: '设备码', oauth: '跳转登录',
  manual: '粘贴凭据', none: '免密',
};
type AccessKind = 'one_click' | 'qr' | 'device' | 'oauth' | 'manual' | 'none';
const accessOf = (p: Platform): { kind: AccessKind; way: string } => {
  if (ACCESS[p.id]) return ACCESS[p.id];
  if (p.auth === 'anon') return { kind: 'none', way: '免密，无需登录' };
  if (p.upstream_kind === 'openai' || !p.upstream_kind) return { kind: 'manual', way: '填官方 API Key' };
  return { kind: 'manual', way: '从客户端 / 网页取登录态后粘贴' };
};
// ★ isAuto / Filter 已随三屏重构退役：「免手动」语义被选择器的 KIND_CHIPS 取代。

/** 分组规则（与 legacy srcGroupOf 同口径，用户拍板 + spec 自报优先）：
 *  ① spec 自报 group 优先（providers/*.toml 的 group 字段，后端随行下发）；
 *  ② 没声明再按 id 前缀推导。只看前缀会归错组（文件名习惯≠契约），也不能按
 *     auth 判（api_key 同时被开放平台/客户端凭据源/60 多个公益站使用）。 */
const SRC_GROUPS = ['custom', 'official', 'sub', 'client', 'free'] as const;
type SrcGroup = (typeof SRC_GROUPS)[number];
const GROUP_OVERRIDE: Record<'official' | 'free', string[]> = {
  official: ['apk-coze', 'kimi-code', 'codex'],
  // 免密免 Key 车道一律进「公益站」：没有账号也没有凭据，归到「客户端接入」
  // 会让人以为需要先登录。anon-ovh / anon-zen 同族但 id 前缀不是 free-，点名。
  free: ['anon-zen', 'anon-ovh', 'kilo', 'pollinations'],
};
const GROUP_META: Record<SrcGroup, { t: string; desc: string; open: boolean }> = {
  custom:   { t: '自定义 API', desc: '自填 名称/协议/URL/Key', open: true },
  official: { t: '开放平台 API', desc: '官方 API Key 直连', open: false },
  sub:      { t: '订阅反代', desc: '订阅账号 OAuth 授权 → 网关反代', open: false },
  client:   { t: '客户端接入', desc: '网页版 / 客户端凭据（Cookie / Token）', open: true },
  free:     { t: '公益站 · 免费车道', desc: '公益中转聚合 + 免 Key 车道', open: true },
};
function srcGroupOf(p: Platform): SrcGroup {
  if ((p as { group?: string }).group && SRC_GROUPS.includes((p as { group?: string }).group as SrcGroup)) {
    return (p as { group?: string }).group as SrcGroup;
  }
  if (p.id.startsWith('custom-')) return 'custom';
  if (p.id.startsWith('api-') || GROUP_OVERRIDE.official.includes(p.id)) return 'official';
  if (p.id.startsWith('sub-')) return 'sub';
  if (p.id.startsWith('free-') || GROUP_OVERRIDE.free.includes(p.id)) return 'free';
  return 'client';
}

/** 接入源 · 三屏结构（2026-11-14 重构，方案见仓库根「接入源重构方案-2026-11-13.md」）：
 *  home(我的接入) → picker(选择器) → wizard(向导) / manage(管理详情)。
 *  旧版把 205 个平台当主角——94% 的面积在展示「你还没接的」；新方案以
 *  「我的源」为主角（出问题的永远排最上），205 退到选择器，接入动作
 *  收敛成 3 步向导（选平台 → 接入 → 完成），粘贴凭据路径边粘边识别。 */
type Screen = 'home' | 'picker' | 'wizard' | 'manage';

/** 接入方式 chips（选择器第一行：用户关心「要花多少力气」，不是业务分类）。 */
const KIND_CHIPS: Array<[AccessKind | 'all', string]> = [
  ['all', '全部'], ['none', '免登录'], ['one_click', '一键导入'], ['qr', '扫码'],
  ['device', '设备码'], ['oauth', '跳转授权'], ['manual', '粘贴凭据'],
];

/** 秒数 → 人话。用服务端给的 s_ago，不要拿 at 自己减（两侧时钟口径不同）。 */
const agoText = (s: number) =>
  s < 60 ? `${Math.round(s)} 秒前`
    : s < 3600 ? `${Math.round(s / 60)} 分钟前`
      : s < 86_400 ? `${Math.round(s / 3600)} 小时前`
        : `${Math.round(s / 86_400)} 天前`;

/** 我的接入的行状态：红=要处理（过期/失败）· 黄=未验活 · 绿=可用 · 灰=已停用。
 *  rank 同时用于排序（小的排上面）。 */
function srcStatus(p: Platform, accs: Account[]): { tone: 'ok' | 'warn' | 'err' | 'mut' | 'brand'; label: string; rank: number } {
  if (!p.enabled) return { tone: 'mut', label: '已停用', rank: 3 };
  if (accs.some((a) => a.needs_relogin)) return { tone: 'err', label: '凭据过期', rank: 0 };
  // 失败次数不能单独当判据：kilo 近 24h 6 次里 3 次成功（50%），和 anon-zen 的
  // 0/5 全失败标成同一个红色，就分不出哪个真该动手。改看成功率。
  const rec = p.recent;
  if (rec && (rec.failed ?? 0) > 0) {
    const ok = rec.success ?? 0, bad = rec.failed ?? 0, tot = ok + bad;
    const rate = Math.round((tot > 0 ? ok / tot : 0) * 100);
    if (ok === 0) return { tone: 'err', label: `${bad} 次全失败`, rank: 0 };
    if (rate < 50) return { tone: 'err', label: `成功率 ${rate}%`, rank: 0 };
    return { tone: 'warn', label: `成功率 ${rate}%`, rank: 1 };
  }
  // 台账之外还有一条来路：验活 / 连通测试的失败会写进 last_error（record_probe）。
  // 只在 24 小时内算数——半年前的一条 402 不代表现在坏，挂上去就是假故障。
  const le = p.last_error;
  if (le?.text && (le.s_ago ?? Number.MAX_SAFE_INTEGER) < 86_400) {
    return { tone: 'err', label: '近期探测失败', rank: 0 };
  }
  // 免密 ≠ 可用：实测里 anon-zen 会 429（免费池额度）、anon-ovh 45s 超时。
  // 绿点会被读成「已验证能出字」，这里用信息色——「不需要凭据」是事实，
  // 「能出字」得靠详情里的连通测试。
  if (p.anon) return { tone: 'brand', label: '免登录', rank: 2 };
  if (accs.length === 0) return { tone: 'warn', label: '未验活', rank: 1 };
  if (!accs.some((a) => a.health?.status === 'ok')) return { tone: 'warn', label: '未验活', rank: 1 };
  return { tone: 'ok', label: '可用', rank: 2 };
}

export function Sources({ platforms, error, refresh }: {
  platforms: PlatformResponse | null; error?: string; refresh: () => void;
}) {
  const [screen, setScreen] = useState<Screen>('home');
  const [sel, setSel] = useState<string | null>(null);
  // 抽屉与「整页详情」并存：抽屉负责「看一眼/改一处就回来」，整页留给需要长时间操作的场景。
  const [drawerId, setDrawerId] = useState<string | null>(null);
  // 账号健康喂「我的接入」的状态点（needs_relogin / 验活结论）。
  const ac = useAsync<{ rows: Account[] }>(() => api.get('/api/accounts'), []);

  const data = platforms;
  const disabledModels = useMemo(
    () => new Set(data?.disabled_models ?? []),
    [data],
  );

  // 已接入 = 有账号 或 免密车道；按 srcStatus.rank 排（需处理最上）。
  const connected = useMemo(() => {
    if (!data) return [];
    const accs = ac.data?.rows ?? [];
    const byId = new Map<string, Account[]>();
    for (const a of accs) {
      const list = byId.get(a.platform) ?? [];
      list.push(a);
      byId.set(a.platform, list);
    }
    return data.rows
      .filter((p) => p.anon || p.accounts_n > 0)
      .sort((a, b) =>
        srcStatus(a, byId.get(a.id) ?? []).rank - srcStatus(b, byId.get(b.id) ?? []).rank
        || a.name.localeCompare(b.name));
  }, [data, ac.data]);

  const current = useMemo(
    () => data?.rows.find((p) => p.id === sel) ?? null,
    [data, sel],
  );
  const drawerP = useMemo(
    () => data?.rows.find((p) => p.id === drawerId) ?? null,
    [data, drawerId],
  );
  // ★ hooks 只能在顶层：connectedIds 在这里算好，picker 分支只消费。
  const connectedIds = useMemo(() => new Set(connected.map((p) => p.id)), [connected]);

  if (!data) return error ? <ErrorBox message={error} onRetry={refresh} /> : <Loading />;

  if (screen === 'picker') {
    return (
      <PickerScreen
        data={data}
        connectedIds={connectedIds}
        onBack={() => setScreen('home')}
        onAdd={(id) => { setSel(id); setScreen('wizard'); }}
        onManage={(id) => { setSel(id); setScreen('manage'); }}
      />
    );
  }
  if (screen === 'wizard' && current) {
    return (
      <WizardScreen
        key={current.id}
        p={current}
        onBack={() => setScreen('picker')}
        onFinished={() => { refresh(); ac.reload(); setScreen('home'); }}
        onChanged={refresh}
      />
    );
  }
  if (screen === 'manage' && current) {
    return (
      <ManageScreen
        p={current}
        disabledModels={disabledModels}
        onChanged={() => { refresh(); ac.reload(); }}
        onBack={() => setScreen('home')}
      />
    );
  }

  return (
    <>
      <HomeScreen
        data={data}
        connected={connected}
        accounts={ac.data?.rows ?? []}
        accountsLoading={ac.loading && !ac.data}
        onOpen={(id) => setDrawerId(id)}
        onAdd={() => setScreen('picker')}
        onVerify={async (accId) => {
          await api.post('/api/accounts', { action: 'verify', id: accId });
        }}
        onVerified={() => { ac.reload(); refresh(); }}
      />
      {drawerP && (
        <SourceDrawer
          p={drawerP}
          disabledModels={disabledModels}
          onChanged={() => { refresh(); ac.reload(); }}
          onClose={() => setDrawerId(null)}
          onFull={() => { setSel(drawerP.id); setDrawerId(null); setScreen('manage'); }}
        />
      )}
    </>
  );
}

/** 屏 1 · 我的接入：出问题的永远在最上，一行看清「怎么接 · 几个账号 · 几个模型」。
 *  2026-11-14：整行可点开右抽屉。原先每行挂一个「管理」按钮——13 行 13 个一模一样的
 *  灰色小按钮，既是最吵的视觉元素，又把详情逼到另一个屏；返回后列表重排，刚才那一行就找不到了。 */
function HomeScreen({ data, connected, accounts, accountsLoading, onOpen, onAdd, onVerify, onVerified }: {
  data: PlatformResponse;
  connected: Platform[];
  accounts: Account[];
  accountsLoading: boolean;
  onOpen: (id: string) => void;
  onAdd: () => void;
  /** 验一个账号：调上游 /api/accounts verify（打真实请求），成功与否都算完成。 */
  onVerify: (accId: string) => Promise<void>;
  /** 全部验完后统一重取一次，避免每条都刷新导致列表跳动。 */
  onVerified: () => void;
}) {
  const byId = useMemo(() => {
    const m = new Map<string, Account[]>();
    for (const a of accounts) {
      const list = m.get(a.platform) ?? [];
      list.push(a);
      m.set(a.platform, list);
    }
    return m;
  }, [accounts]);

  const [q, setQ] = useState('');
  const ql = q.trim().toLowerCase();
  const shown = ql
    ? connected.filter((p) => `${p.name} ${p.id}`.toLowerCase().includes(ql))
    : connected;

  // 四档分组。之前把「未验活」和「失败」并进同一个「需要处理」——13 个源里 10 个顶着
  // 黄点被算成要处理，实际只有 2 个真失败，用户一进来就被假的红色警报淹了。
  // 「没验过」和「验过且失败」是两种事，必须分开。
  const groups = useMemo(() => {
    const bad: Platform[] = [], unknown: Platform[] = [], good: Platform[] = [], off: Platform[] = [];
    for (const p of shown) {
      const st = srcStatus(p, byId.get(p.id) ?? []);
      if (!p.enabled) off.push(p);
      else if (st.tone === 'err') bad.push(p);
      // warn 有两种：没验过活（看一眼即可），和跑过但成功率不高（要动手）。
      // 按 label 分开，别把「成功率 50%」混进「还没验过」那一堆里。
      else if (st.tone === 'warn') (st.label === '未验活' ? unknown : bad).push(p);
      else good.push(p);
    }
    return [
      { key: 'bad', title: '需要处理', hint: '凭据过期或近期请求失败', items: bad },
      { key: 'unknown', title: '待验证', hint: '还没验过活，不代表不能用', items: unknown },
      { key: 'good', title: '正常', hint: '', items: good },
      { key: 'off', title: '已停用', hint: '', items: off },
    ];
  }, [shown, byId]);

  // 验活：这批账号从接入到现在一次都没验过，界面只能标「未验活」——等于没回答
  // 「到底能不能用」。这里给一个显式入口，逐个数顺序验（每次打一次上游），
  // 不自动跑：验活要发真实请求，得由用户自己点。
  const unknownAccs = useMemo(
    () => shown.flatMap((p) => (byId.get(p.id) ?? []).filter((a) => a.health?.status !== 'ok' && !a.needs_relogin)),
    [shown, byId],
  );
  const [verifying, setVerifying] = useState<{ done: number; total: number; name: string } | null>(null);
  const runVerify = async () => {
    if (verifying || unknownAccs.length === 0) return;
    setVerifying({ done: 0, total: unknownAccs.length, name: '' });
    for (let i = 0; i < unknownAccs.length; i++) {
      setVerifying({ done: i, total: unknownAccs.length, name: unknownAccs[i].name || unknownAccs[i].id });
      try { await onVerify(unknownAccs[i].id); } catch { /* 单条失败不影响继续 */ }
      setVerifying({ done: i + 1, total: unknownAccs.length, name: '' });
    }
    setVerifying(null);
    onVerified();
  };

  const row = (p: Platform) => {
    const st = srcStatus(p, byId.get(p.id) ?? []);
    const a = accessOf(p);
    return (
      <button
        className={'src-home-row' + (st.tone === 'err' ? ' bad' : '')}
        key={p.id}
        title={`${p.id} · ${p.region ?? ''}`}
        onClick={() => onOpen(p.id)}
      >
        <span className={'sdot ' + st.tone} />
        <span className="src-home-main">
          <b>{p.name}</b>
          {/* 副标题不再以平台 id 打头：id 对「这个源要不要用」没有信息量，挪进 tooltip。 */}
          <span className="faint fs-xs">{a.way} · {p.accounts_n} 个账号 · {p.models_n} 个模型</span>
        </span>
        <span className={'pill ' + st.tone}>{st.label}</span>
        <span className="src-home-go" aria-hidden="true">›</span>
      </button>
    );
  };

  return (
    <>
      <div className="row mb-3" style={{ alignItems: 'center' }}>
        <div>
          <b>我的接入</b>
          <span className="faint fs-xs ml-2">{connected.length} 个源 · {data.total} 个可选</span>
        </div>
        {connected.length >= 8 && (
          <input
            className="q ml-auto"
            style={{ maxWidth: 200, marginRight: 8 }}
            placeholder="搜名字 / id…"
            value={q}
            onChange={(e) => setQ(e.target.value)}
          />
        )}
        <button
          className="btn pri"
          style={{ marginLeft: connected.length >= 8 ? 0 : 'auto' }}
          onClick={onAdd}
        >＋ 接入新源</button>
      </div>
      <Card>
        {accountsLoading && connected.length === 0 ? <Loading />
          : connected.length === 0 ? (
            <Empty>还没有接入任何源。点右上角「＋ 接入新源」，按引导 3 步接入第一个。</Empty>
          ) : shown.length === 0 ? (
            <Empty>没有匹配「{q}」的源</Empty>
          ) : (
            <div className="src-home-rows">
              {groups.map((g) => g.items.length === 0 ? null : (
                <div className="src-home-group" key={g.key}>
                  <div className="src-bucket-h">
                    {g.title}<span className="src-bucket-n">{g.items.length}</span>
                    {g.hint && <span className="src-bucket-note">{g.hint}</span>}
                    {g.key === 'unknown' && unknownAccs.length > 0 && (
                      <button
                        className="btn sm gh src-bucket-act"
                        disabled={!!verifying}
                        onClick={runVerify}
                        title="逐个调用上游验活（会发真实请求，可能较慢）"
                      >
                        {verifying
                          ? `验活中 ${verifying.done}/${verifying.total}${verifying.name ? ' · ' + verifying.name : ''}`
                          : `验活未验账号 · ${unknownAccs.length}`}
                      </button>
                    )}
                  </div>
                  {g.items.map(row)}
                </div>
              ))}
            </div>
          )}
        <div className="faint fs-xs mt-2">点任意一行看详情 · 灰色的行已停用，不参与路由</div>
      </Card>
    </>
  );
}

/** 右抽屉：从列表就地展开详情，不离开列表。
 *  为什么不做「点进去再返回」：返回时列表按状态重排，用户找不到刚才看的那一行。 */
function SourceDrawer({ p, disabledModels, onChanged, onClose, onFull }: {
  p: Platform; disabledModels: Set<string>; onChanged: () => void;
  onClose: () => void; onFull: () => void;
}) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') onClose(); };
    document.addEventListener('keydown', onKey);
    const prev = document.body.style.overflow;
    document.body.style.overflow = 'hidden';
    return () => {
      document.removeEventListener('keydown', onKey);
      document.body.style.overflow = prev;
    };
  }, [onClose]);
  return (
    <>
      <div className="src-drawer-mask" onClick={onClose} />
      <aside className="src-drawer" role="dialog" aria-label={`${p.name} 详情`}>
        <div className="src-drawer-h">
          <span className="src-drawer-t">{p.name}</span>
          <button className="btn sm gh" onClick={onFull}>整页打开</button>
          <button className="btn sm gh" onClick={onClose} aria-label="关闭">✕</button>
        </div>
        <div className="src-drawer-b">
          <PlatformDetail
            key={p.id}
            p={p}
            disabledModels={disabledModels}
            onChanged={onChanged}
            hideTitle
          />
        </div>
      </aside>
    </>
  );
}

/** 屏 2 · 选择器：一行接入方式 chips（要花多少力气）+ 折叠的业务分组，搜索在标题行。 */
function PickerScreen({ data, connectedIds, onBack, onAdd, onManage }: {
  data: PlatformResponse;
  connectedIds: Set<string>;
  onBack: () => void;
  onAdd: (id: string) => void;
  onManage: (id: string) => void;
}) {
  const [kind, setKind] = useState<AccessKind | 'all'>('all');
  const [group, setGroup] = useState<SrcGroup | 'all'>('all');
  const [q, setQ] = useState('');
  // 分组折叠沿用旧口径（localStorage 持久化；搜索时强制全展开）。
  const [userToggled, setUserToggled] = useState<Record<string, boolean>>(() => {
    try { return JSON.parse(localStorage.getItem('aigw-src-fold') ?? '{}') as Record<string, boolean>; }
    catch { return {}; }
  });
  const groupIsOpen = (g: string): boolean => {
    if (userToggled[g] !== undefined) return userToggled[g];
    return GROUP_META[g as SrcGroup]?.open ?? true;
  };
  const toggleGroup = (g: string) => {
    setUserToggled((old) => {
      const next = { ...old, [g]: !groupIsOpen(g) };
      try { localStorage.setItem('aigw-src-fold', JSON.stringify(next)); } catch { /* 忽略 */ }
      return next;
    });
  };

  const rows = useMemo(() => {
    return data.rows.filter((p) => {
      if (kind !== 'all' && accessOf(p).kind !== kind) return false;
      if (group !== 'all' && srcGroupOf(p) !== group) return false;
      if (!q) return true;
      const s = q.toLowerCase();
      return p.name.toLowerCase().includes(s) || p.id.toLowerCase().includes(s) || p.notes.toLowerCase().includes(s);
    });
  }, [data, kind, group, q]);

  const kindCount = (k: AccessKind | 'all') =>
    k === 'all' ? data.total : data.rows.filter((p) => accessOf(p).kind === k).length;

  return (
    <>
      <div className="row mb-3" style={{ alignItems: 'center' }}>
        <div>
          <b>接入新源</b>
          <span className="faint fs-xs ml-2">{data.total} 个可选</span>
        </div>
        {/* 搜索并进标题行：原先它单独占一行，加上两行 chips 一共三行筛选，
            第一屏只看得见四五个平台——来这儿的人通常是带着目标来的，先给搜索。 */}
        <input className="q" style={{ maxWidth: 240, marginLeft: 'auto' }} placeholder="搜名称 / id / 说明…"
          value={q} onChange={(e) => setQ(e.target.value)} />
        <button className="btn gh" onClick={onBack}>← 返回</button>
      </div>
      <div className="src-list-filters mb-2">
        {KIND_CHIPS.map(([k, label]) => (
          <button key={k} className={'chip' + (kind === k ? ' on' : '')} onClick={() => setKind(k)}>
            {label} {kindCount(k)}
          </button>
        ))}
      </div>
      {/* 业务分组是第二层筛选，大多数人用不上；收进折叠区，省下一行高度。 */}
      <details className="src-adv mb-2">
        <summary>
          按业务分组筛选
          {group !== 'all' && <> · <b>{GROUP_META[group].t}</b></>}
          <span className="faint">（官方 API / 订阅反代 / 客户端接入 / 公益站 / 自定义）</span>
        </summary>
        <div className="src-list-filters mt-2">
          <button className={'chip' + (group === 'all' ? ' on' : '')} onClick={() => setGroup('all')}>业务分组 · 全部</button>
          {SRC_GROUPS.map((g) => (
            <button key={g} className={'chip' + (group === g ? ' on' : '')} onClick={() => setGroup(g)}>
              {GROUP_META[g].t} {data.rows.filter((p) => srcGroupOf(p) === g).length}
            </button>
          ))}
        </div>
      </details>
      <Card>
        <div className="src-list-vp" style={{ maxHeight: '62vh' }}>
          {rows.length === 0 && <div className="faint p-3">没有匹配的平台</div>}
          {SRC_GROUPS.map((g) => {
            const gRows = rows.filter((p) => srcGroupOf(p) === g);
            if (gRows.length === 0) return null;
            const searching = q.trim() !== '' || kind !== 'all' || group !== 'all';
            const show = searching || groupIsOpen(g);
            return (
              <div key={g} className={'src-group' + (show ? ' open' : '')}>
                <button className="src-group-h" onClick={() => toggleGroup(g)} title={GROUP_META[g].desc}>
                  <span className="chev">{show ? '▾' : '▸'}</span>
                  {GROUP_META[g].t}
                  <span className="faint fs-xs">{gRows.length}</span>
                </button>
                {show && gRows.map((p) => {
                  const a = accessOf(p);
                  const tag = ['manual', 'none'].includes(a.kind) ? null : a.kind;
                  const isConnected = connectedIds.has(p.id);
                  return (
                    <div className="src-row static" key={p.id} title={`${p.name} · ${p.id} · ${a.way}`}>
                      <span className={'dot ' + (p.anon ? 'on' : isConnected ? 'ok' : 'off')} />
                      <span className="nm">{p.name}</span>
                      {tag && <span className={'ac-tag ac-' + tag} title={a.way}>{LABEL[tag]}</span>}
                      {/* 0 不代表这个平台没模型，而是还没拉过 live 清单；写成「0 模型」会被读成「接了也没用」。 */}
                      <span className="faint fs-xs">{p.models_n > 0 ? `${p.models_n} 模型` : '模型待拉取'}</span>
                      {isConnected
                        ? <button className="btn sm gh" onClick={() => onManage(p.id)}>管理</button>
                        : <button className="btn sm pri" onClick={() => onAdd(p.id)}>接入</button>}
                    </div>
                  );
                })}
              </div>
            );
          })}
        </div>
      </Card>
    </>
  );
}

/** 屏 3 · 向导：选平台（已选）→ 接入（按方式自动分支）→ 完成（模型 + 可复制 curl）。 */
function WizardScreen({ p, onBack, onFinished, onChanged }: {
  p: Platform;
  onBack: () => void;
  onFinished: () => void;
  onChanged: () => void;
}) {
  const kind = accessOf(p).kind;
  const [step, setStep] = useState<'access' | 'done'>(kind === 'none' ? 'done' : 'access');
  const [text, setText] = useState('');
  const [preview, setPreview] = useState('');
  const [msg, setMsg] = useState<{ tone?: 'ok' | 'err'; text: string } | null>(null);
  const [busy, setBusy] = useState(false);

  // ★ 粘贴凭据边粘边识别（方案屏 3 的「识别到：Cookie · 4 个键值对」）：
  //   /api/auth preview 只分类不落盘；350ms 防抖，清空即清提示。
  useEffect(() => {
    const t = text.trim();
    if (!t) { setPreview(''); return; }
    const h = window.setTimeout(async () => {
      try {
        const r = await api.post('/api/auth', { action: 'preview', text: t }) as { detail?: string };
        setPreview(r.detail ?? '');
      } catch { setPreview(''); }
    }, 350);
    return () => window.clearTimeout(h);
  }, [text]);

  const save = async (fromClient: boolean) => {
    if (!fromClient && !text.trim()) { setMsg({ tone: 'err', text: '请先粘贴凭据' }); return; }
    setBusy(true);
    setMsg({ text: fromClient ? '正在从本机客户端读取凭据并验活…' : '正在保存并验活…' });
    try {
      const r = await api.post('/api/auth', fromClient
        ? { action: 'save', platform: p.id, from_client: true }
        : { action: 'save', platform: p.id, secret: text.trim() }) as {
        ok?: boolean; message?: string; verified?: boolean;
      };
      onChanged();
      if (r?.ok) {
        setMsg({ tone: 'ok', text: (r.message || '已保存') + (r.verified ? '（验活通过）' : '') });
        setStep('done');
      } else {
        setMsg({ tone: 'err', text: r?.message || '保存失败' });
      }
    } catch (e) {
      setMsg({ tone: 'err', text: '失败：' + (e instanceof Error ? e.message : String(e)) });
    } finally { setBusy(false); }
  };

  const firstModel = p.models[0] ?? '';
  const curl = `curl ${location.origin}/v1/chat/completions \\\n  -H "Authorization: Bearer <你的访问密钥>" \\\n  -H "Content-Type: application/json" \\\n  -d '{"model":"${firstModel}@${p.id}","messages":[{"role":"user","content":"hi"}]}'`;

  return (
    <>
      <div className="row mb-3" style={{ alignItems: 'center' }}>
        <div>
          <b>接入 {p.name}</b>
          <span className="faint fs-xs ml-2">{accessOf(p).way}</span>
        </div>
        <button className="btn gh ml-auto" onClick={onBack}>← 返回选择器</button>
      </div>
      <div className="wiz-steps mb-3">
        <span className="wiz-step done">✓ 选平台</span>
        <span className="wiz-line" />
        <span className={'wiz-step' + (step === 'access' ? ' now' : ' done')}>{step === 'access' ? '②' : '✓'} 接入</span>
        <span className="wiz-line" />
        <span className={'wiz-step' + (step === 'done' ? ' now' : '')}>③ 完成</span>
      </div>
      <div className="src-split">
        <div>
          {step === 'access' && (
            <Card title={`接入 · ${LABEL[kind] ?? '引导'}`}>
              {kind === 'none' && (
                <Note tone="ok">免密车道无需任何凭据，模型已可直接调用。右下「完成」看接入结果。</Note>
              )}
              {kind === 'one_click' && (
                <>
                  <Note>本机客户端已登录过 {p.name}。点下面按钮，网关自动从客户端数据文件读取凭据并验活。</Note>
                  <button className="btn pri mt-2" disabled={busy} onClick={() => save(true)}>从本机客户端导入</button>
                </>
              )}
              {kind === 'manual' && (
                <>
                  <Note>到平台网页复制登录态（Cookie / Token），粘贴到下面。保存即自动验活，失败给原因。</Note>
                  {/* 「去平台网页复制」这句话本身是个空指令：不知道从哪复制的人卡在这里，
                      知道的人也想少点两下。给一个直达登录页的按钮 + 一条可折叠的取法说明。 */}
                  <div className="row mt-2" style={{ alignItems: 'flex-start' }}>
                    {p.login_url && (
                      <a className="btn sm" href={p.login_url} target="_blank" rel="noopener noreferrer">
                        ① 打开 {p.name} 登录页 ↗
                      </a>
                    )}
                    <details className="src-notes" style={{ flex: 1 }}>
                      <summary>怎么取 Cookie（3 步）</summary>
                      <div className="note mt-2">
                        1. 在上一步打开的页面里登录（手机号 / 扫码都行）<br />
                        2. 按 F12 → 顶部选「Application / 应用」→ 左栏 Cookies → 点该站点的域名<br />
                        3. 在 Cookie 列表里 Ctrl+A 全选 → 右键 Copy → 粘贴到下面的框
                        <div className="faint fs-xs mt-2">
                          只拿到一个 Token 也能用：F12 → Network → 点任意一个请求 → 复制
                          Authorization 或 token 头的值。
                        </div>
                      </div>
                    </details>
                  </div>
                  <textarea
                    className="q mt-2 mono"
                    style={{ width: '100%', minHeight: 110 }}
                    placeholder={'粘贴凭据…\n支持：Cookie（a=b;c=d）· Token/JWT · JSON'}
                    value={text}
                    onChange={(e) => setText(e.target.value)}
                  />
                  {preview && <div className="faint fs-xs mt-2">识别到：{preview}</div>}
                  <button className="btn pri mt-2" disabled={busy || !text.trim()} onClick={() => save(false)}>保存并验活</button>
                </>
              )}
              {['qr', 'device', 'oauth'].includes(kind) && (
                <AuthPanel p={p} onChanged={onChanged} onDone={() => { onChanged(); setStep('done'); }} />
              )}
              {msg && <Note tone={msg.tone}>{msg.text}</Note>}
            </Card>
          )}
          {step === 'done' && (
            <Card title="✓ 已接入">
              <Note tone="ok">
                {p.name} 已入库，模型已参与路由。下面命令可直接验证（把密钥换成你的）：
              </Note>
              <pre className="note mono mt-2" style={{ whiteSpace: 'pre-wrap', overflowWrap: 'anywhere' }}>{curl}</pre>
              <div className="row mt-2">
                <button className="btn sm" onClick={() => { void navigator.clipboard?.writeText(curl); }}>复制命令</button>
                <button className="btn pri" onClick={onFinished}>完成，回到我的接入</button>
              </div>
            </Card>
          )}
        </div>
        <div>
          <Card title="这个源能提供">
            <div className="kv">
              <div><span>模型</span><b>{p.models_n > 0 ? `${p.models_n} 个` : '待拉取'}</b></div>
              <div><span>接入方式</span><b>{LABEL[kind] ?? '—'}</b></div>
              <div><span>区域</span><b>{p.region ?? '—'}</b></div>
              {/* 接入前显示「已启用/已停用」是平台规格的开关，用户在这一步读不懂；
                  换成「凭证存了几个」才是他关心的：这次接入到底成没成。 */}
              <div><span>凭证</span><b>{p.accounts_n > 0 ? `已存 ${p.accounts_n} 个` : '待填写'}</b></div>
            </div>
          </Card>
          <Card title="客户端配置" className="mt-3">
            <div className="kv">
              <div><span>base_url</span><code className="mono">{location.origin}/v1</code></div>
              <div><span>api_key</span><code className="mono">「运行配置 → 访问密钥」创建</code></div>
              <div><span>model</span><code className="mono">{firstModel ? `${firstModel}@${p.id}` : '见模型清单'}</code></div>
            </div>
          </Card>
        </div>
      </div>
    </>
  );
}

/** 管理屏：复用既有 PlatformDetail（登录/账号/模型/启停全套），只加返回。 */
function ManageScreen({ p, disabledModels, onChanged, onBack }: {
  p: Platform;
  disabledModels: Set<string>;
  onChanged: () => void;
  onBack: () => void;
}) {
  return (
    <>
      <div className="row mb-3">
        <button className="btn gh" onClick={onBack}>← 返回我的接入</button>
      </div>
      <PlatformDetail key={p.id} p={p} disabledModels={disabledModels} onChanged={onChanged} />
    </>
  );
}

function PlatformDetail({ p, disabledModels, onChanged, hideTitle }: {
  p: Platform;
  disabledModels: Set<string>;
  onChanged: () => void;
  /** 抽屉里渲染时置 true：名字已经显示在抽屉标题栏，卡片再写一遍就是重复。 */
  hideTitle?: boolean;
}) {
  const a = accessOf(p);
  // 保存/导入的即时状态：验活要打上游（实测最长 15s+），alert 是模态的、
  // 会把整页冻住——期间必须让用户看到「正在验活」，否则以为卡死。
  const [credMsg, setCredMsg] = useState<{ tone: 'ok' | 'err' | 'busy'; text: string } | null>(null);
  // 模型开关的即时反馈；实际状态以 onChanged() 重取后的 disabledModels 为准。
  const [modelMsg, setModelMsg] = useState('');
  // ★ 模型多起来（api-* 平台动辄上百条）平铺成一堵墙，加搜索过滤。
  const [modelQ, setModelQ] = useState('');
  // ★ 模型连通测试（gpt-load/Agent2API 模式）：input 默认首模型，就地显示结果。
  const [testModel, setTestModel] = useState('');
  const [testBusy, setTestBusy] = useState(false);
  const [testRes, setTestRes] = useState<{ ok: boolean; text: string } | null>(null);
  // 停用平台的二次确认（替代 window.confirm：原生弹窗会冻住整页，
  // 且在浏览器里不可样式化，与整体视觉割裂）。
  const [confirmOff, setConfirmOff] = useState(false);
  const [platMsg, setPlatMsg] = useState('');
  // 凭据草稿：换掉原先「document.getElementById 取值」的写法——
  // Cookie 动辄上千字符，单行 input 里只看得见尾巴，粘完根本没法确认自己粘了什么。
  const [credDraft, setCredDraft] = useState('');
  const [credPreview, setCredPreview] = useState('');
  useEffect(() => {
    const t = credDraft.trim();
    if (!t) { setCredPreview(''); return; }
    const h = window.setTimeout(async () => {
      try {
        const r = await api.post('/api/auth', { action: 'preview', text: t }) as { detail?: string };
        setCredPreview(r.detail ?? '');
      } catch { setCredPreview(''); }
    }, 350);
    return () => window.clearTimeout(h);
  }, [credDraft]);
  // 单账号验活：接入页最该回答「这个号还能不能用」，原先这里只有一串「未验活」。
  const [verifyId, setVerifyId] = useState<string | null>(null);
  const verifyAccount = async (accId: string) => {
    setVerifyId(accId);
    try {
      const r = await api.post('/api/accounts', { action: 'verify', id: accId }) as { ok?: boolean; message?: string };
      setPlatMsg(r?.ok === false ? `验活失败：${r.message ?? '未知原因'}` : '验活完成，健康列已更新');
    } catch (e) {
      setPlatMsg('验活失败：' + (e instanceof Error ? e.message : String(e)));
    } finally {
      setVerifyId(null);
      onChanged();
    }
  };
  const toggleModel = async (model: string) => {
    const bare = model.includes('@') ? model.slice(0, model.lastIndexOf('@')) : model;
    setModelMsg(`正在切换 ${bare}…`);
    try {
      await api.post('/api/platforms', { action: 'toggle_model', model: bare });
      setModelMsg('');
      onChanged();
    } catch (e) {
      setModelMsg('切换失败：' + (e instanceof Error ? e.message : String(e)));
    }
  };

  // ★ 模型连通测试：/api/probe-model 单发真实请求（max_tokens=16），结果就地显示。
  const runModelTest = async () => {
    const m = (testModel || p.models[0] || '').trim();
    if (!m) { setTestRes({ ok: false, text: '没有可测试的模型' }); return; }
    setTestBusy(true);
    setTestRes(null);
    try {
      const r = await api.post('/api/probe-model', { model: `${m}@${p.id}` }) as {
        ok?: boolean; ms?: number; reply?: string; message?: string;
      };
      setTestRes(r?.ok
        ? { ok: true, text: `✓ ${r.ms}ms${r.reply ? ` · 「${r.reply}」` : ''}` }
        : { ok: false, text: `✗ ${r?.message ?? '失败'}` });
    } catch (e) {
      setTestRes({ ok: false, text: '✗ ' + (e instanceof Error ? e.message : String(e)) });
    } finally { setTestBusy(false); }
  };
  const saveCred = (fromClient: boolean) => {
    if (!fromClient && !credDraft.trim()) { setCredMsg({ tone: 'err', text: '请先粘贴凭据' }); return; }
    setCredMsg({ tone: 'busy', text: fromClient ? '正在从本机客户端读取凭据并验活…' : '正在保存并验活…' });
    const req = fromClient
      ? api.post<{ ok?: boolean; message?: string; source?: string; credential_replaced?: boolean; verified?: boolean }>(
          '/api/auth', { action: 'save', platform: p.id, from_client: true })
      : api.post<{ ok?: boolean; message?: string; source?: string; credential_replaced?: boolean; verified?: boolean }>(
          '/api/auth', { action: 'save', platform: p.id, secret: credDraft.trim() });
    req.then((r) => {
      if (r.ok === false) {
        setCredMsg({ tone: 'err', text: '失败：' + (r.message ?? '未知原因') });
        return;
      }
      const parts: string[] = [];
      if (fromClient && r.source) parts.push(`来源：${r.source}`);
      parts.push(r.credential_replaced ? '已替换既有凭据' : '已作为新账号存入');
      if (r.verified === true) parts.push('验活通过 ✓');
      else if (r.verified === false) parts.push('⚠ 验活未通过，凭据可能无效（可用一次真实对话再确认）');
      setCredMsg({ tone: r.verified === false ? 'err' : 'ok', text: parts.join(' · ') });
      if (!fromClient) setCredDraft('');
      onChanged();
    }).catch((e: unknown) => {
      setCredMsg({ tone: 'err', text: '失败：' + (e instanceof Error ? e.message : String(e)) });
    });
  };
  return (
    <>
      <Card title={hideTitle ? undefined : <span>{p.name}</span>}>
        <div className="detail-meta">
          {!p.enabled && <Pill tone="mut">已停用</Pill>}
          <Pill tone={p.accounts_n > 0 ? 'ok' : 'mut'}>{a.way}</Pill>
          <span className="mono" title="平台 id（路由与排查用）">{p.id}</span>
          <span>· {p.models_n} 个模型</span>
          <span>· {p.region ?? '—'}</span>
        </div>
        {/* 最近一次失败：验活和连通测试都会写这一条。之前这个字段后端一直在下发，
            前端从来没渲染——用户只能看到「失败」，看不到「为什么失败」。 */}
        {p.last_error?.text && (
          <Note tone={p.last_error.s_ago != null && p.last_error.s_ago > 86_400 ? undefined : 'err'}>
            <b>上次失败</b>
            {p.last_error.s_ago != null && <span className="faint"> · {agoText(p.last_error.s_ago)}</span>}
            {p.last_error.status ? <span className="faint"> · HTTP {p.last_error.status}</span> : null}
            <div className="mt-2 mono fs-xs" style={{ overflowWrap: 'anywhere' }}>{p.last_error.text}</div>
          </Note>
        )}
        {/* 平台级启停：停用后 /v1 不再路由该平台全部模型（legacy 同款操作）。
            启用中的平台把「停用」收进折叠：这是低频且破坏性的动作，摆在卡片第一行
            会让人每次进抽屉都先看见一个红色入口。已停用的平台反过来——启用是恢复，直接给。 */}
        {p.enabled ? (
          <details className="src-notes" style={{ marginTop: 'var(--sp-3)' }}>
            <summary>危险操作 · 停用这个平台</summary>
            <div className="row mt-2">
              <button
                className={'btn sm gh' + (confirmOff ? ' danger' : '')}
                onClick={async () => {
                  // 停用是破坏性的（客户端立刻调不通）：第一次点击只翻成确认态，
                  // 4 秒内再点才执行，避免误触。
                  if (!confirmOff) {
                    setConfirmOff(true);
                    window.setTimeout(() => setConfirmOff(false), 4000);
                    return;
                  }
                  setConfirmOff(false);
                  try {
                    await api.post('/api/platforms', { action: 'toggle_platform', id: p.id, enabled: false });
                    setPlatMsg('已停用：客户端调它的模型会得到「平台已停用」');
                    onChanged();
                  } catch (e) { setPlatMsg('操作失败：' + (e instanceof Error ? e.message : String(e))); }
                }}
              >
                {confirmOff ? '再点确认停用' : '⏸ 停用平台'}
              </button>
              <span className="faint fs-xs">停用后客户端调它的模型会得到「平台已停用」</span>
            </div>
          </details>
        ) : (
          <div className="row" style={{ marginTop: 'var(--sp-3)' }}>
            <button
              className="btn sm pri"
              onClick={async () => {
                setPlatMsg('');
                try {
                  await api.post('/api/platforms', { action: 'toggle_platform', id: p.id, enabled: true });
                  setPlatMsg('✔ 已启用，重新参与路由');
                  onChanged();
                } catch (e) { setPlatMsg('操作失败：' + (e instanceof Error ? e.message : String(e))); }
              }}
            >
              ▶ 启用平台
            </button>
            <span className="faint fs-xs">这个平台目前停用，不参与路由</span>
          </div>
        )}
        {platMsg && <Note tone={platMsg.startsWith('✔') || platMsg.startsWith('已停用') ? 'ok' : 'err'}>{platMsg}</Note>}
      </Card>

      <Card title="登录">
        {/* 只给一句话：怎么登录。平台 notes 是给排查用的技术档案，
            默认折叠（用户明确要求「不要多事」），想看再点开。 */}
        <div className="row" style={{ alignItems: 'center', gap: 8 }}>
          <span className="faint small">{a.way}</span>
          {p.login_url && (
            <a className="btn sm gh" style={{ marginLeft: 'auto' }} href={p.login_url}
              target="_blank" rel="noopener noreferrer">打开登录页 ↗</a>
          )}
        </div>
        {p.notes && (
          <details className="src-notes">
            <summary>详细说明 / 排查资料</summary>
            <div className="note mt-2">{p.notes}
              {p.login_url && <>注册地址：<a href={p.login_url} target="_blank" rel="noopener noreferrer">{p.login_url}</a></>}
            </div>
          </details>
        )}
        {/* ★ 设备码 / 跳转授权 / 扫码登录入口：按后端返回形状分支渲染 + 自调度轮询。 */}
        {['qr', 'device', 'oauth'].includes(a.kind) && <AuthPanel p={p} onChanged={onChanged} />}
        {/* ★ 免密平台（anon）原先也摆着「粘贴凭据 + 保存凭据」，
            与上面那句「免费，无需登录」自相矛盾。改成可选项折叠起来：
            少数免密站允许自带 Key 提额度，想填的人仍然找得到。 */}
        {a.kind === 'none' ? (
          <details className="src-notes mt-2">
            <summary>可选：填自己的 API Key（提高额度 / 少撞共享限流）</summary>
            <div className="row mt-2">
              <input className="q mono" placeholder="粘贴 API Key（不填也能用）…"
                value={credDraft} onChange={(e) => setCredDraft(e.target.value)} />
              <button className="btn" onClick={() => saveCred(false)}>保存凭据</button>
            </div>
          </details>
        ) : (
          <>
            {/* 多行 + 边粘边识别：Cookie 是一长串 k=v，单行框里只能看见最后几个字符，
                用户没有机会确认「我粘的是不是那一整串」。识别只报形状，不落盘。 */}
            <textarea
              className="q mono"
              style={{ width: '100%', minHeight: 76, marginTop: 'var(--sp-2)' }}
              placeholder={'粘贴凭据…\n支持 Cookie（a=b; c=d）· Token / JWT · JSON'}
              value={credDraft}
              onChange={(e) => setCredDraft(e.target.value)}
            />
            <div className="faint fs-xs" style={{ marginTop: 4 }}>
              {credPreview ? <>识别到：<b>{credPreview}</b></> : '粘贴后自动识别类型，保存时调用上游验活'}
            </div>
            <div className="row" style={{ marginTop: 'var(--sp-2)' }}>
              <button className="btn pri" disabled={!credDraft.trim() || credMsg?.tone === 'busy'}
                onClick={() => saveCred(false)}>保存并验活</button>
              {a.kind === 'one_click' && (
                <button className="btn" onClick={() => saveCred(true)}>从本机客户端导入</button>
              )}
            </div>
          </>
        )}
        {credMsg && <Note tone={credMsg.tone === 'ok' ? 'ok' : credMsg.tone === 'err' ? 'err' : undefined}>{credMsg.text}</Note>}
      </Card>

      {(p.accounts?.length ?? 0) > 0 && (
        <Card title={`账号 · ${p.accounts!.length}`}>
          {/* 窄屏（1024）下四列会顶到卡片边，包一层横向滚动 */}
          <div className="table-scroll">
          <table>
            <thead>
              <tr><th>账号</th><th>状态</th><th>健康</th><th>积分</th><th></th></tr>
            </thead>
            <tbody>
              {(p.accounts ?? []).map((acc) => (
                <tr key={acc.id}>
                  <td><b>{acc.name || acc.id}</b><span className="faint mono fs-xs" style={{ marginLeft: 6 }}>{acc.id.slice(0, 8)}</span></td>
                  <td><Pill tone={acc.enabled ? 'ok' : 'mut'}>{acc.enabled ? '启用' : '停用'}</Pill>
                    {acc.needs_relogin && <span className="pill warn" style={{ marginLeft: 4 }}>本机解不开</span>}</td>
                  <td>{acc.health?.label
                    ? <span className={'pill ' + (acc.health.status === 'ok' ? 'ok' : 'warn')}>{acc.health.label}</span>
                    : <span className="faint">未验活</span>}
                    {acc.cooling_s != null && acc.cooling_s > 0 && <span className="faint fs-xs" style={{ marginLeft: 6 }}>冷却 {Math.round(acc.cooling_s)}s</span>}</td>
                  <td className="mono">{acc.credit != null ? acc.credit.toLocaleString('en-US') : <span className="faint">未查</span>}</td>
                  <td>
                    <button className="btn sm gh" disabled={verifyId === acc.id || acc.needs_relogin}
                      title={acc.needs_relogin ? '凭据本机解不开，验活没有意义，请重新粘贴' : '向上游发一次真实请求确认凭据'}
                      onClick={() => verifyAccount(acc.id)}>
                      {verifyId === acc.id ? '验活中…' : '验活'}
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          </div>
        </Card>
      )}

      <Card title={<span>模型 · 已启用 {p.models_on}/{p.models_n}</span>}>
        {p.models.length === 0
          ? <div className="faint">这个平台没有声明模型清单（live 拉取）</div>
          : (() => {
              const ql = modelQ.trim().toLowerCase();
              const shown = ql ? p.models.filter((m) => m.toLowerCase().includes(ql)) : p.models;
              const offN = p.models.filter((m) => disabledModels.has(m.includes('@') ? m.slice(0, m.lastIndexOf('@')) : m)).length;
              return (
                <>
                  {p.models.length > 12 && (
                    <div className="row mb-2">
                      <input className="q" placeholder={`在 ${p.models.length} 个模型里搜…`}
                        value={modelQ} onChange={(e) => setModelQ(e.target.value)} />
                      <span className="faint fs-xs ml-auto" style={{ whiteSpace: 'nowrap' }}>
                        {ql ? `匹配 ${shown.length}` : `共 ${p.models.length}`}{offN > 0 ? ` · 已停 ${offN}` : ''}
                      </span>
                    </div>
                  )}
                  <div className="model-chips">
                    {shown.map((m) => {
                      const bare = m.includes('@') ? m.slice(0, m.lastIndexOf('@')) : m;
                      const off = disabledModels.has(bare);
                      return (
                        <button
                          key={m}
                          className={'model-chip mono' + (off ? ' off' : '')}
                          title={off ? `${bare} 已停用，点击启用` : `${bare} 启用中，点击停用`}
                          onClick={() => toggleModel(m)}
                        >
                          {bare}
                          {off && <span className="chip-x">已停</span>}
                        </button>
                      );
                    })}
                    {shown.length === 0 && <span className="faint fs-xs">没有匹配的模型名</span>}
                  </div>
                </>
              );
            })()}
        {modelMsg && <Note>{modelMsg}</Note>}
        {/* ★ 模型连通测试（gpt-load/Agent2API 的测试对话框模式）：
            管理面任意模型当场打一发真实请求（max_tokens=16），结果就地显示。
            与车道探针共用后端分类（/api/probe-model），失败原因同形状。 */}
        {p.models.length > 0 && (
          <div className="row mt-2" style={{ alignItems: 'center' }}>
            <input
              className="q mono"
              style={{ maxWidth: 320 }}
              list={'models-' + p.id}
              placeholder="要测试的模型…"
              value={testModel || p.models[0]}
              onChange={(e) => setTestModel(e.target.value)}
            />
            <datalist id={'models-' + p.id}>
              {p.models.map((m) => <option key={m} value={m} />)}
            </datalist>
            <button className="btn sm" disabled={testBusy} onClick={runModelTest}>
              {testBusy ? '测试中…' : '⚡ 连通测试'}
            </button>
            {testRes && <span className={'fs-xs ' + (testRes.ok ? 'c-ok' : 'c-err')}>{testRes.text}</span>}
          </div>
        )}
        {p.models.length > 0 && <div className="faint fs-xs mt-2">点击模型块切换启用/停用（按裸模型名记账，跨平台生效）。连通测试会向上游发一次真实请求。</div>}
      </Card>
    </>
  );
}

/* ═══════════════════════════════════════════════════════════════════════
   登录授权面板（2026-11-06 补回——React 重构时整条登录链路丢失）。
   与 legacy authStart/authPoll 同状态机，按平台类型三分支：
   · qr：显示二维码（服务端 qr_image / 前端文本兜底）+ 自调度轮询
   · 跳转授权：显式「打开授权页」链接（window.open 会被拦）+ 自动轮询
   · 设备码：user_code 单独成行 + 手动查询按钮
   过期自动重试 3 次（豆包/百度二维码只有 1–3 分钟）。
   ═══════════════════════════════════════════════════════════════════════ */
interface StartResp {
  ok?: boolean; status?: string; message?: string;
  login_url?: string; qr_image?: string; qr_text?: string;
  user_code?: string; callback_warning?: string; id?: string;
}
interface PollResp {
  ok?: boolean; message?: string;
  session?: { status?: string; message?: string };
}

const QR_HINTS: Record<string, string> = {
  'apk-doubao': '用豆包 / 抖音 App 扫码，在手机上确认登录',
  'apk-kuku': '用百度 App / 百度网盘 App 扫一扫，在手机上确认登录',
  'apk-loomy': '用微信扫一扫，在手机上确认登录',
  'apk-raccoon': '用微信扫一扫（进入「商汤小浣熊」小程序），在手机上确认登录',
  'apk-metaso': '用微信扫一扫，在手机上确认登录',
  'web-glm': '用微信扫一扫，在手机上确认登录',
};

function AuthPanel({ p, onChanged, onDone }: { p: Platform; onChanged: () => void; onDone?: () => void }) {
  type Phase =
    | { kind: 'idle' }
    | { kind: 'busy' }
    | { kind: 'qr'; img?: string; text?: string; hint: string }
    | { kind: 'redirect'; url: string; code?: string; warn?: string }
    | { kind: 'manual'; code?: string }
    | { kind: 'done'; text: string }
    | { kind: 'fail'; text: string };
  const [phase, setPhase] = useState<Phase>({ kind: 'idle' });
  const [pollMsg, setPollMsg] = useState('');
  const sessionRef = useRef<{ id?: string; tries: number; polls: number }>({ tries: 0, polls: 0 });
  const timerRef = useRef<number | null>(null);
  const inflightRef = useRef(false);
  const aliveRef = useRef(true);

  // ★ 换平台时：停掉旧会话的轮询与计时器，并把面板**重置回 idle**——
  //   只 stop 不 reset 的话，豆包的二维码/轮询文案会留在 MiniMax 的面板里
  //   （实测：切平台后按钮区为空、note 还是旧平台的「等待扫码」）。
  useEffect(() => {
    aliveRef.current = true;
    return () => {
      aliveRef.current = false;
      if (timerRef.current) { clearTimeout(timerRef.current); timerRef.current = null; }
      inflightRef.current = false;
    };
  }, [p.id]);

  // p.id 变化的重置单独放在一个 effect：cleanup 先停旧，body 再清状态。
  // （合成一个 effect 时 body 会先于旧 cleanup 跑，顺序不对。）
  useEffect(() => {
    setPhase({ kind: 'idle' });
    setPollMsg('');
    sessionRef.current = { tries: 0, polls: 0 };
  }, [p.id]);

  const stop = () => {
    if (timerRef.current) { clearTimeout(timerRef.current); timerRef.current = null; }
    inflightRef.current = false;
  };

  const poll = async () => {
    const id = sessionRef.current.id;
    if (!id || inflightRef.current || !aliveRef.current) return;
    inflightRef.current = true;
    let r: PollResp;
    try {
      r = await api.post<PollResp>('/api/auth', { action: 'poll', id });
    } catch (e) {
      inflightRef.current = false;
      if (aliveRef.current) setPollMsg('查询失败：' + (e instanceof Error ? e.message : String(e)));
      return;
    }
    inflightRef.current = false;
    if (!aliveRef.current || sessionRef.current.id !== id) return; // 换了新会话：丢弃旧响应

    if (r.ok && r.session?.status === 'success') {
      stop();
      setPhase({ kind: 'done', text: '✓ ' + (r.session.message || '登录成功，已入库') });
      setPollMsg('');
      onChanged();
      // ★ 向导模式：登录成功即自动进下一步（方案屏 3：成功自动前进，不用手点）
      onDone?.();
      return;
    }
    const msg = r.session?.message || r.message || '还没完成，稍后再查';
    const expired = msg.includes('过期') || msg.includes('失效') || msg.includes('已取消');
    const waiting = msg.includes('等待授权中');
    // 二维码过期是常态（豆包/百度 1–3 分钟）：自动换一张，最多 3 次。
    if (expired) {
      if (sessionRef.current.tries < 3) {
        sessionRef.current.tries += 1;
        setPollMsg(`二维码已过期，正在自动刷新（第 ${sessionRef.current.tries} 次）…`);
        timerRef.current = window.setTimeout(() => { if (aliveRef.current) void start(); }, 600);
        return;
      }
      stop();
      setPollMsg(msg + '——请点「开始登录」重新生成。');
      return;
    }
    setPollMsg(msg);
    if (waiting) {
      sessionRef.current.polls += 1;
      if (sessionRef.current.polls > 150) { // 3s × 150 ≈ 7.5 分钟
        stop();
        setPollMsg('等太久了（约 7 分钟还没拿到授权回调）。可能这次授权页没走完，或本机回调端口被占用——请把浏览器跳转后地址栏的完整 URL 粘贴到下方「粘贴凭据」框提交。');
        return;
      }
    }
    // 自调度：轮询回来再排下一次（库库长轮询 ~30s，setInterval 会叠请求——legacy 教训）
    timerRef.current = window.setTimeout(() => { if (aliveRef.current) void poll(); }, waiting ? 3000 : 1200);
  };

  const start = async () => {
    stop();
    sessionRef.current = { tries: 0, polls: 0 };
    setPhase({ kind: 'busy' });
    setPollMsg('');
    let r: StartResp;
    try {
      r = await api.post<StartResp>('/api/auth', { action: 'start', platform: p.id });
    } catch (e) {
      setPhase({ kind: 'fail', text: '启动失败：' + (e instanceof Error ? e.message : String(e)) });
      return;
    }
    if (!aliveRef.current) return;
    if (r.status === 'error' || r.ok === false) {
      setPhase({ kind: 'fail', text: r.message || '启动失败' });
      return;
    }
    sessionRef.current.id = r.id;
    if (r.qr_image || r.qr_text) {
      setPhase({ kind: 'qr', img: r.qr_image, text: r.qr_text, hint: QR_HINTS[p.id] ?? '扫码并在手机上确认登录' });
      timerRef.current = window.setTimeout(() => { if (aliveRef.current) void poll(); }, 1200);
      return;
    }
    if (r.login_url) {
      // 必须显式给可点链接：window.open 弹窗拦截很常见，只靠它用户会失去所有入口。
      window.open(r.login_url, '_blank', 'noopener');
      setPhase({ kind: 'redirect', url: r.login_url, code: r.user_code || undefined, warn: r.callback_warning || undefined });
      timerRef.current = window.setTimeout(() => { if (aliveRef.current) void poll(); }, 1500);
      return;
    }
    setPhase({ kind: 'manual', code: r.user_code || undefined });
  };

  return (
    <div className="auth-panel">
      {phase.kind === 'idle' && (
        <button className="btn pri" onClick={start}>
          {p.id.startsWith('apk-doubao') ? '生成扫码二维码' : '开始登录'}
        </button>
      )}
      {phase.kind === 'busy' && <span className="faint">正在生成授权会话…</span>}
      {phase.kind === 'qr' && (
        <div>
          <div className="qrwrap">
            {phase.img
              ? <img className="qr" src={phase.img} alt="二维码" style={{ width: 200, height: 200 }} />
              : <div className="note">此平台返回的是二维码文本（需手动机具）：{phase.text}</div>}
          </div>
          <div className="faint fs-xs" style={{ textAlign: 'center' }}>{phase.hint}（二维码有有效期，失效后自动重试）</div>
        </div>
      )}
      {phase.kind === 'redirect' && (
        <div>
          <div className="note">已打开授权页，等待你在浏览器里完成授权…</div>
          {phase.code && <div className="usercode">设备码：<b>{phase.code}</b>（在授权页里输入）</div>}
          <div className="row">
            <a className="btn pri" href={phase.url} target="_blank" rel="noopener noreferrer">打开授权页 →</a>
          </div>
          {phase.warn && <Note tone="warn">{phase.warn}</Note>}
        </div>
      )}
      {phase.kind === 'manual' && (
        <div>
          <div className="note">已生成授权会话</div>
          {phase.code && <div className="usercode">输入设备码：<b>{phase.code}</b></div>}
          <button className="btn" onClick={() => void poll()}>授权完成后，点这里查询</button>
        </div>
      )}
      {phase.kind === 'done' && <Note tone="ok">{phase.text}</Note>}
      {phase.kind === 'fail' && <Note tone="err">{phase.text}</Note>}
      {pollMsg && (
        <div className="note mt-2">{pollMsg}
          {phase.kind !== 'done' && phase.kind !== 'fail' && <span className="faint fs-xs">（自动轮询中…）</span>}
        </div>
      )}
    </div>
  );
}
