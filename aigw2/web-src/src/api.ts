/** 后端 API 客户端：所有请求走这里，统一错误处理与面板令牌。 */
export class ApiError extends Error {
  constructor(public status: number, message: string) {
    super(message);
    this.name = 'ApiError';
  }
}

function withToken(): RequestInit {
  // 面板令牌由旧版脚本存在 cookie / localStorage；新框架沿用，避免两套管控。
  return {};
}

async function request<T = unknown>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(path, {
    ...withToken(),
    ...init,
    headers: {
      'Content-Type': 'application/json',
      ...(init?.headers ?? {}),
    },
  });
  if (!res.ok) {
    let msg = `HTTP ${res.status}`;
    try {
      const j = (await res.json()) as { message?: string; error?: { message?: string } };
      msg = j.message ?? j.error?.message ?? msg;
    } catch { /* 非 JSON 错误体，用状态码 */ }
    throw new ApiError(res.status, msg);
  }
  return (await res.json()) as T;
}

export const api = {
  /** timeoutMs：可选的整体超时。用于「不阻塞首屏」的接口——
   *  例如 /api/update-check 要打 GitHub，国内网络下可能挂十几秒，
   *  没有超时的话页面会一直停在「检查中…」。 */
  get: <T = unknown>(path: string, timeoutMs?: number) =>
    request<T>(path, timeoutMs ? { signal: AbortSignal.timeout(timeoutMs) } : undefined),
  post: <T = unknown>(path: string, body: unknown) =>
    request<T>(path, { method: 'POST', body: JSON.stringify(body) }),
};
/** 常用后端响应形状。 */
export interface Health {
  ok: boolean;
  service: string;
  version: string;
  milestone: string;
  build: { profile: string; uptime_s: number; target: string; commit?: string; dirty?: boolean };
  platforms: number;
  token_required: boolean;
  tasks: Record<string, TaskStat>;
  credits: { total: number; accounts: number };
  db: { backend: string; events: number; bytes?: number };
  logs?: { files: number; bytes: number };
  archives?: { files: number; bytes: number };
  /** 数据目录（本地信息，随 health 一起下发，不用等远端检查）。 */
  data_dir?: string | null;
  /** 最近一次落盘失败（各 Store 只 warn 不抛错，这里是唯一能看见它的地方）。 */
  persist_error?: { file: string; s_ago: number; error: string } | null;
}

export interface TaskStat {
  ok_runs: number;
  err_runs: number;
  last_ok: string | null;
  last_ok_s_ago: number | null;
  last_err: string | null;
  last_err_s_ago: number | null;
}

export interface Platform {
  id: string;
  name: string;
  enabled: boolean;
  auth: string;
  region?: string;
  accounts_n: number;
  /** 该平台的账号明细（掩码名/健康/积分，secret 不下发）。 */
  accounts?: Array<{
    id: string;
    name: string;
    enabled: boolean;
    needs_relogin: boolean;
    health: { status?: string; label?: string; age_secs?: number } | null;
    cooling_s?: number;
    credit?: number | null;
  }>;
  usable: boolean;
  anon: boolean;
  placeholder: boolean;
  upstream_kind: string;
  models: string[];
  models_n: number;
  models_on: number;
  login_methods: string[];
  login_url: string;
  notes: string;
  credit_total: number | null;
  recent: { requests: number; success: number; failed: number; cancelled: number } | null;
  /** 最近一次失败（验活 / 请求 / 连通测试都会写）：面板据此说清「为什么不能用」。
   *  s_ago 是服务端算好的秒数，前端不要自己拿 at 减（两边时钟口径不同）。 */
  last_error: { at?: number; s_ago?: number; status?: number; text?: string } | null;
  rates?: Record<string, number>;
  /** 分组（spec 自报，providers/*.toml 的 group 字段）。 */
  group?: string;
}

export interface PlatformResponse {
  rows: Platform[];
  total: number;
  disabled_models: string[];
  disabled_platforms: string[];
}

export interface Account {
  id: string;
  name: string;
  platform: string;
  platform_name: string;
  enabled: boolean;
  kind: string;
  secret_len: number;
  anon: boolean;
  needs_relogin: boolean;
  balance_supported: boolean;
  health: { status?: string; label?: string; age_secs?: number } | null;
  credit?: number;
  cooling_s?: number;
  profile?: { name?: string; email?: string; plan?: string };
  token_limit?: number | null;
}

export interface AccountsResponse {
  rows: Account[];
  total: number;
  daily_checkin: boolean;
  daily_growth: boolean;
  checkin_task?: unknown;
}

export interface Usage {
  requests: number;
  success: number;
  failed: number;
  cancelled: number;
  tokensIn: number;
  tokensOut: number;
  latency: { avg: number; p50: number; p95: number; samples: number };
  ttfb: { p50: number; p95: number; samples: number };
  byPlatform: { rows: Array<{ key: string; requests: number; success: number; failed: number; cancelled: number }> };
  byModel: { rows: Array<{ key: string; requests: number; success: number; failed: number; cancelled: number }> };
}

export interface PoolState {
  cooling: unknown[];
  inflight: unknown[];
  max_inflight: number;
  sticky_entries: number;
  sticky: { total: number; truncated: boolean; ttl_s: number };
  waf: unknown[];
}

export interface AutoConfig {
  daily_checkin: boolean;
  daily_growth: boolean;
  run_hour: number;
  run_minute: number;
  per_platform: boolean;
  checkin_platforms: string[];
  /** 下次自动执行（unix 秒）；总开关关闭时为 null/undefined。 */
  next_run?: number | null;
}

export interface CheckinConfigResponse {
  ok: boolean;
  cfg: AutoConfig;
  platforms: Array<{ id: string; name: string }>;
}

export interface TaskRecord {
  ts: number;
  source: string;
  task: string;
  platform: string;
  account: string;
  outcome: string;
  detail: string;
  /** 逐动作明细（MiraiHub growth_center「查看 N 项明细」同款）；旧记录为空。 */
  steps?: Array<{ step: string; ok: boolean; message: string; reward?: number }>;
  step_count?: number;
}

export interface TaskRecordsResponse {
  ok: boolean;
  rows: TaskRecord[];
  total: number;
  shown: number;
  limit: number;
  offset: number;
}
