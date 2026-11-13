import type { SiteUsagePrice as TaskUsagePrice } from "./types";

// AITREEZ（NewAPI 分支）`billing_expr` 的最小只读求值器：系数即真实的 美元/百万 Token 单价，结算与上游同一公式：
// quota = round(expr ÷ 1e6 × 500000 × 分组倍率)。仅支持定价用到的语法（四则、比较、逻辑、三元、tier、fixed、
// max/min/abs/ceil/floor、hour/minute/weekday/month/day）；`param()`、`header()`、`has()` 依赖请求内容，一律视为不支持。
// 任务用量表达式（视频等异步任务）只认 `u("seconds")`、`u("requests")`、`u("resolution")`，结果直接是美元（不除 1e6）：
// quota = round(expr × 500000 × 分组倍率)，与上游 `task quota = 表达式结果(USD) × QuotaPerUnit × groupRatio` 一致，且不得与 Token 变量混用。

export type BillingTokens = {
  p: number;
  c: number;
  len: number;
  cr: number;
  cc: number;
  cc1h: number;
  img: number;
  imgCr: number;
  imgO: number;
  ai: number;
  ao: number;
};

export type BillingEvaluation = {
  // 表达式原始输出：美元 × 1e6（即 美元/百万 Token 系数 × Token 数）；fixed(x) 返回 x × 1e6。
  cost: number;
  tier: string | null;
  fixedPrice: number | null;
};

export class BillingExprUnsupportedError extends Error {}

type Node =
  | { t: "num"; v: number }
  | { t: "str"; v: string }
  | { t: "id"; v: string }
  | { t: "un"; op: string; a: Node }
  | { t: "bin"; op: string; a: Node; b: Node }
  | { t: "cond"; c: Node; a: Node; b: Node }
  | { t: "call"; f: string; args: Node[] }
  | { t: "usage"; key: TaskUsageKey };

export type CompiledBillingExpr = { source: string; root: Node; vars: ReadonlySet<string>; usageKeys: ReadonlySet<TaskUsageKey> };

// 网关能从请求取得的任务用量事实：时长（秒）、次数、分辨率；其他键无法核实，按不支持处理。
export const taskUsageKeys = ["seconds", "requests", "resolution"] as const;
export type TaskUsageKey = typeof taskUsageKeys[number];
export type TaskUsageFacts = { seconds?: number; requests?: number; resolution?: string };

const tokenVariables = ["p", "c", "len", "cr", "cc", "cc1h", "img", "img_cr", "img_o", "ai", "ao", "image_count"] as const;
const callableFunctions = new Set(["tier", "fixed", "max", "min", "abs", "ceil", "floor", "hour", "minute", "weekday", "month", "day"]);
const unsupportedFunctions = new Set(["param", "header", "has"]);

function tokenize(source: string): string[] {
  const out: string[] = [];
  const pattern = /\s*(?:(\d+\.?\d*(?:[eE][+-]?\d+)?|\.\d+)|([A-Za-z_][A-Za-z0-9_]*)|("(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*')|(&&|\|\||==|!=|<=|>=|[-+*/%()<>?:,!]))/y;
  let index = 0;
  while (index < source.length) {
    pattern.lastIndex = index;
    const match = pattern.exec(source);
    if (!match) {
      if (!source.slice(index).trim()) break;
      throw new BillingExprUnsupportedError(`无法解析的表达式片段：${source.slice(index, index + 16)}`);
    }
    out.push(match[1] ?? match[2] ?? match[3] ?? match[4]!);
    index = pattern.lastIndex;
  }
  return out;
}

export function compileBillingExpr(source: string): CompiledBillingExpr {
  const tokens = tokenize(source);
  const vars = new Set<string>();
  const usageKeys = new Set<TaskUsageKey>();
  let pos = 0;
  const peek = () => tokens[pos];
  const take = () => tokens[pos++];
  const expect = (value: string) => {
    if (take() !== value) throw new BillingExprUnsupportedError(`表达式缺少 ${value}`);
  };
  const leftAssoc = (next: () => Node, ops: string[]) => () => {
    let left = next();
    while (ops.includes(peek() ?? "")) left = { t: "bin", op: take()!, a: left, b: next() };
    return left;
  };
  const primary = (): Node => {
    const token = take();
    if (token === undefined) throw new BillingExprUnsupportedError("表达式意外结束");
    if (token === "(") {
      const inner = ternary();
      expect(")");
      return inner;
    }
    if (/^[\d.]/.test(token)) return { t: "num", v: Number(token) };
    if (token[0] === '"' || token[0] === "'") return { t: "str", v: JSON.parse(token[0] === '"' ? token : `"${token.slice(1, -1).replace(/"/g, '\\"')}"`) as string };
    if (/^[A-Za-z_]/.test(token)) {
      if (peek() === "(") {
        take();
        if (token === "u") {
          const keyToken = take();
          const key = keyToken?.[0] === '"' || keyToken?.[0] === "'" ? keyToken.slice(1, -1) : undefined;
          if (!key || !(taskUsageKeys as readonly string[]).includes(key)) throw new BillingExprUnsupportedError(`不支持的任务用量 u(${keyToken ?? ""})`);
          expect(")");
          usageKeys.add(key as TaskUsageKey);
          return { t: "usage", key: key as TaskUsageKey };
        }
        if (unsupportedFunctions.has(token)) throw new BillingExprUnsupportedError(`表达式使用了依赖请求内容的函数 ${token}()`);
        if (!callableFunctions.has(token)) throw new BillingExprUnsupportedError(`不支持的函数 ${token}()`);
        const args: Node[] = [];
        if (peek() !== ")") {
          do args.push(ternary()); while (peek() === "," && take());
        }
        expect(")");
        return { t: "call", f: token, args };
      }
      if (token === "true" || token === "false") return { t: "num", v: token === "true" ? 1 : 0 };
      if (!(tokenVariables as readonly string[]).includes(token)) throw new BillingExprUnsupportedError(`不支持的变量 ${token}`);
      vars.add(token);
      return { t: "id", v: token };
    }
    throw new BillingExprUnsupportedError(`表达式出现意外符号 ${token}`);
  };
  const unary = (): Node => {
    if (peek() === "-" || peek() === "!" || peek() === "+") return { t: "un", op: take()!, a: unary() };
    return primary();
  };
  const multiplicative = leftAssoc(unary, ["*", "/", "%"]);
  const additive = leftAssoc(multiplicative, ["+", "-"]);
  const comparison = leftAssoc(additive, ["<", "<=", ">", ">="]);
  const equality = leftAssoc(comparison, ["==", "!="]);
  const and = leftAssoc(equality, ["&&"]);
  const or = leftAssoc(and, ["||"]);
  function ternary(): Node {
    const cond = or();
    if (peek() !== "?") return cond;
    take();
    const a = ternary();
    expect(":");
    return { t: "cond", c: cond, a, b: ternary() };
  }
  const root = ternary();
  if (pos < tokens.length) throw new BillingExprUnsupportedError(`表达式末尾多余内容 ${tokens[pos]}`);
  if (usageKeys.size && vars.size) throw new BillingExprUnsupportedError("任务用量表达式不能混用 Token 变量");
  return { source, root, vars, usageKeys };
}

// 星期与时刻按 IANA 时区取值，星期日为 0，与 Go 的 time.Weekday 一致；时区无效按 UTC。
function zonedField(at: Date, zone: string, field: "hour" | "minute" | "weekday" | "month" | "day"): number {
  const options: Intl.DateTimeFormatOptions = { timeZone: zone || "UTC", hourCycle: "h23" };
  let formatter: Intl.DateTimeFormat;
  try {
    formatter = new Intl.DateTimeFormat("en-US", { ...options, hour: "numeric", minute: "numeric", weekday: "short", month: "numeric", day: "numeric" });
  } catch {
    formatter = new Intl.DateTimeFormat("en-US", { timeZone: "UTC", hourCycle: "h23", hour: "numeric", minute: "numeric", weekday: "short", month: "numeric", day: "numeric" });
  }
  const parts = Object.fromEntries(formatter.formatToParts(at).map(part => [part.type, part.value]));
  if (field === "weekday") return ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].indexOf(parts.weekday!);
  return Number(parts[field]);
}

export function evaluateBillingExpr(
  compiled: CompiledBillingExpr,
  tokens: BillingTokens,
  options: { imageCount?: number; at?: Date; usage?: TaskUsageFacts } = {},
): BillingEvaluation {
  const at = options.at ?? new Date();
  const env: Record<string, number> = {
    p: tokens.p, c: tokens.c, len: tokens.len, cr: tokens.cr, cc: tokens.cc, cc1h: tokens.cc1h,
    img: tokens.img, img_cr: tokens.imgCr, img_o: tokens.imgO, ai: tokens.ai, ao: tokens.ao,
    image_count: options.imageCount ?? 1,
  };
  const result: BillingEvaluation = { cost: 0, tier: null, fixedPrice: null };
  const run = (node: Node): number | string => {
    switch (node.t) {
      case "num": case "str": return node.v;
      case "id": return env[node.v]!;
      case "usage": {
        const value = options.usage?.[node.key];
        if (value === undefined) throw new BillingExprUnsupportedError(`缺少计费用量 ${node.key}`);
        return value;
      }
      case "un": {
        const value = run(node.a) as number;
        return node.op === "-" ? -value : node.op === "!" ? Number(!value) : value;
      }
      case "cond": return run(node.c) ? run(node.a) : run(node.b);
      case "bin": {
        if (node.op === "&&") return Number(Boolean(run(node.a)) && Boolean(run(node.b)));
        if (node.op === "||") return Number(Boolean(run(node.a)) || Boolean(run(node.b)));
        const a = run(node.a) as number;
        const b = run(node.b) as number;
        switch (node.op) {
          case "+": return a + b;
          case "-": return a - b;
          case "*": return a * b;
          case "/": return a / b;
          case "%": return a % b;
          case "<": return Number(a < b);
          case "<=": return Number(a <= b);
          case ">": return Number(a > b);
          case ">=": return Number(a >= b);
          case "==": return Number(a === b);
          default: return Number(a !== b);
        }
      }
      case "call": {
        const args = node.args.map(run);
        const first = args[0] as number;
        switch (node.f) {
          case "tier": result.tier = String(args[0]); return args[1] as number;
          case "fixed": result.fixedPrice = first; return first * 1_000_000;
          case "max": return Math.max(first, args[1] as number);
          case "min": return Math.min(first, args[1] as number);
          case "abs": return Math.abs(first);
          case "ceil": return Math.ceil(first);
          case "floor": return Math.floor(first);
          default: return zonedField(at, String(args[0] ?? ""), node.f as "hour" | "minute" | "weekday" | "month" | "day");
        }
      }
    }
  };
  const value = run(compiled.root);
  if (typeof value !== "number" || !Number.isFinite(value)) throw new BillingExprUnsupportedError("表达式结果不是有限数值");
  result.cost = value;
  return result;
}

export type UsageDetail = {
  promptTokens: number;
  completionTokens: number;
  cachedTokens?: number;
  cacheCreationTokens?: number;
  cacheCreation1hTokens?: number;
};

// 与上游 BuildTieredTokenParams（OpenAI 语义）一致：len 为完整输入长度；表达式单独计价的缓存分项从 p 中扣除并下限为 0。
export function buildBillingTokens(usage: UsageDetail, vars: ReadonlySet<string>): BillingTokens {
  const prompt = Math.max(usage.promptTokens, 0);
  const cc1h = Math.max(usage.cacheCreation1hTokens ?? 0, 0);
  let cc = Math.max(usage.cacheCreationTokens ?? 0, 0);
  let cr = Math.max(usage.cachedTokens ?? 0, 0);
  // 缓存读写都按未调整前缀上报时，写入部分在读取内重复计数，只保留写入价。
  if (cr > prompt) cr = prompt;
  if (cc > prompt) cc = prompt;
  if (cr > 0 && cc > 0 && cr + cc > prompt && cc <= cr) cr -= cc;
  let p = prompt;
  if (vars.has("cr")) p -= cr;
  if (vars.has("cc")) p -= cc;
  if (vars.has("cc1h")) p -= cc1h;
  return {
    p: Math.max(p, 0), c: Math.max(usage.completionTokens, 0), len: prompt,
    cr, cc, cc1h, img: 0, imgCr: 0, imgO: 0, ai: 0, ao: 0,
  };
}

const zeroTokens: BillingTokens = { p: 0, c: 0, len: 0, cr: 0, cc: 0, cc1h: 0, img: 0, imgCr: 0, imgO: 0, ai: 0, ao: 0 };
// 周日 12:00（UTC）：不落在任何工作日高峰时段，用于提取基础单价。
const offPeakProbeTime = new Date("2026-01-04T12:00:00Z");

export type TokenPriceRates = {
  input: number;
  output: number;
  cacheRead?: number;
  cacheWrite?: number;
  cacheWrite1h?: number;
};

export type ResolvedTokenPricing = {
  // 基础档（len 最小、非高峰时段）的 美元/百万 Token 单价，系数即上游展示价，未乘分组倍率。
  base: TokenPriceRates;
  // 表达式含 len 分档时，最大输入长度档的单价。
  longContext?: TokenPriceRates;
  // 表达式含时段条件（hour/weekday 等）。
  timeBased: boolean;
};

function probeRates(compiled: CompiledBillingExpr, len: number): TokenPriceRates | null {
  const probe = (key: keyof BillingTokens) =>
    evaluateBillingExpr(compiled, { ...zeroTokens, len, [key]: 1 }, { at: offPeakProbeTime }).cost;
  try {
    const input = probe("p");
    const output = probe("c");
    return {
      input,
      output,
      ...(compiled.vars.has("cr") ? { cacheRead: probe("cr") } : {}),
      ...(compiled.vars.has("cc") ? { cacheWrite: probe("cc") } : {}),
      ...(compiled.vars.has("cc1h") ? { cacheWrite1h: probe("cc1h") } : {}),
    };
  } catch {
    return null;
  }
}

// 展示价为分段探测结果，去掉浮点乘法残留位（系数最多 12 位有效数字）。
const clean = (value: number) => Number(value.toPrecision(12));
function cleanRates(rates: TokenPriceRates): TokenPriceRates {
  return Object.fromEntries(Object.entries(rates).map(([key, value]) => [key, clean(value)])) as TokenPriceRates;
}

export function resolveTokenPricing(source: string): ResolvedTokenPricing {
  const compiled = compileBillingExpr(source);
  if (compiled.usageKeys.size) throw new BillingExprUnsupportedError("任务用量表达式不按 Token 计价");
  if (compiled.vars.has("img") || compiled.vars.has("img_cr") || compiled.vars.has("img_o") || compiled.vars.has("ai") || compiled.vars.has("ao")) {
    throw new BillingExprUnsupportedError("表达式含图片或音频分项计价，暂不支持");
  }
  const base = probeRates(compiled, 0);
  if (!base || !Number.isFinite(base.input) || !Number.isFinite(base.output) || base.input < 0 || base.output < 0) {
    throw new BillingExprUnsupportedError("无法从表达式得到有效的基础单价");
  }
  const high = compiled.vars.has("len") ? probeRates(compiled, 1e12) : null;
  const longContext = high && JSON.stringify(cleanRates(high)) !== JSON.stringify(cleanRates(base)) ? cleanRates(high) : undefined;
  return {
    base: cleanRates(base),
    ...(longContext ? { longContext } : {}),
    timeBased: /\b(?:hour|minute|weekday|month|day)\s*\(/.test(source),
  };
}

// 按次计价：`tier(name, fixed(x)) [* image_count]` 取 x；其他含 fixed 的结构不支持。
export function resolveFixedPrice(source: string): number {
  const compiled = compileBillingExpr(source);
  const evaluation = evaluateBillingExpr(compiled, zeroTokens, { imageCount: 1, at: offPeakProbeTime });
  if (evaluation.fixedPrice === null || !(evaluation.fixedPrice > 0)) throw new BillingExprUnsupportedError("表达式不是有效的按次固定价格");
  return clean(evaluation.fixedPrice);
}

export function billingExprUsesFixed(source: string): boolean {
  return /\bfixed\s*\(/.test(source);
}

export function billingExprUsesTaskUsage(source: string): boolean {
  return /\bu\s*\(/.test(source);
}

function collectResolutionValues(node: Node, out: Set<string>): void {
  if (node.t === "bin" && (node.op === "==" || node.op === "!=")) {
    const [usage, literal] = node.a.t === "usage" ? [node.a, node.b] : [node.b, node.a];
    if (usage.t === "usage" && usage.key === "resolution" && literal.t === "str") out.add(literal.v);
  }
  if (node.t === "un") collectResolutionValues(node.a, out);
  if (node.t === "bin") { collectResolutionValues(node.a, out); collectResolutionValues(node.b, out); }
  if (node.t === "cond") { collectResolutionValues(node.c, out); collectResolutionValues(node.a, out); collectResolutionValues(node.b, out); }
  if (node.t === "call") for (const arg of node.args) collectResolutionValues(arg, out);
}

// 解析任务用量表达式的展示与校验单价：逐个分辨率探测，并核对时长、次数为线性计价，非线性或负价一律不支持。
// ACT: 只覆盖上游可视化编辑器生成的规范形状（常数 + u(数值) × 单价，按分辨率三元分档）；其他写法按不支持下架，需要时再扩展。
export function resolveTaskUsagePricing(source: string): TaskUsagePrice[] {
  const compiled = compileBillingExpr(source);
  if (!compiled.usageKeys.size) throw new BillingExprUnsupportedError("表达式未使用任务用量");
  if (billingExprUsesFixed(source)) throw new BillingExprUnsupportedError("任务用量表达式不支持 fixed()");
  const resolutions = new Set<string>();
  collectResolutionValues(compiled.root, resolutions);
  // 空串不匹配任何档位，用来探测兜底分支。
  const probes = compiled.usageKeys.has("resolution") ? [...resolutions, ""] : [""];
  const prices: TaskUsagePrice[] = [];
  const seen = new Set<string>();
  for (const resolution of probes) {
    const at = (seconds: number, requests: number) =>
      evaluateBillingExpr(compiled, zeroTokens, { at: offPeakProbeTime, usage: { seconds, requests, resolution } });
    const zero = at(0, 0);
    const base = zero.cost;
    const perSecond = at(1, 0).cost - base;
    const perRequest = at(0, 1).cost - base;
    const linear = [[2, 0], [0, 2], [3, 5]].every(([seconds, requests]) =>
      Math.abs(at(seconds!, requests!).cost - (base + perSecond * seconds! + perRequest * requests!)) <= 1e-9 * Math.max(1, Math.abs(base) + Math.abs(perSecond) * 3 + Math.abs(perRequest) * 5));
    if (!linear) throw new BillingExprUnsupportedError("任务用量表达式不是按时长或次数线性计价");
    if (![base, perSecond, perRequest].every(value => Number.isFinite(value) && value >= -1e-12)) {
      throw new BillingExprUnsupportedError("任务用量表达式含负数或无效价格");
    }
    if (base <= 0 && perSecond <= 1e-12 && perRequest <= 1e-12) throw new BillingExprUnsupportedError("任务用量表达式价格为 0");
    const tier = zero.tier ?? (resolution || "base");
    const price: TaskUsagePrice = {
      tier,
      ...(resolution ? { resolution } : {}),
      ...(base > 1e-12 ? { base: clean(base) } : {}),
      ...(perSecond > 1e-12 ? { perSecond: clean(perSecond) } : {}),
      ...(perRequest > 1e-12 ? { perRequest: clean(perRequest) } : {}),
    };
    const key = JSON.stringify({ ...price, resolution: undefined });
    // 兜底分支与某个已列出的档位完全相同时不重复展示。
    if (!resolution && seen.has(key)) continue;
    seen.add(key);
    prices.push(price);
  }
  return prices;
}

// 任务用量表达式求值：返回美元成本，结算前先核对所需用量齐全。
export function evaluateTaskUsageCost(compiled: CompiledBillingExpr, usage: TaskUsageFacts, at: Date): number {
  const { cost } = evaluateBillingExpr(compiled, zeroTokens, { at, usage });
  return cost;
}

// 把倍率计价的模型折成等价的表达式：系数为 美元/百万 Token（model_ratio × 2 为基准）。
// 缓存读取仅在上游配置了 cache_ratio 时单列；缓存写入仅在配置了 create_cache_ratio 时单列，Claude 系的 1 小时写入沿用上游 6÷3.75 倍。
export function buildRatioBillingExpr(input: {
  modelRatio: number;
  completionRatio: number;
  cacheRatio?: number;
  createCacheRatio?: number;
  claudeFamily?: boolean;
}): string {
  const base = input.modelRatio * 2;
  const term = (name: string, factor: number) => `${name} * ${clean(base * factor)}`;
  const parts = [term("p", 1), term("c", input.completionRatio)];
  if (input.cacheRatio !== undefined) parts.push(term("cr", input.cacheRatio));
  if (input.createCacheRatio !== undefined) {
    parts.push(term("cc", input.createCacheRatio));
    if (input.claudeFamily) parts.push(term("cc1h", input.createCacheRatio * (6 / 3.75)));
  }
  return `tier("base", ${parts.join(" + ")})`;
}
