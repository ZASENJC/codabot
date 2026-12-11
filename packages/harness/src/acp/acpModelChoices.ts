import type { AcpConfigChoice, AcpConfigOption, AcpRouterRoute, AcpRouterStatus, AcpVendor } from "@coda/contracts/harnessAcp";

// DeepSeek Harness（dsh）模型弹层用的纯逻辑：把后端展平的模型选项按来源分区、判断 Coda 分区能不能用、
// 取真实模型 ID 给图标，以及按工程目录记住所选模型与强度。

/** `dsh` 的模型选项值是 JSON 编码的 `["路由","模型"]`：显示与取图标时才拆开，发回后端一律用原值。 */
export function parseModelValue(value: string): { route: string; model: string } | null {
  if (!value.startsWith("[")) return null;
  try {
    const parsed: unknown = JSON.parse(value);
    if (Array.isArray(parsed) && parsed.length === 2 && typeof parsed[0] === "string" && typeof parsed[1] === "string") {
      return { route: parsed[0], model: parsed[1] };
    }
  } catch {
    // 不是 JSON 就按普通值处理。
  }
  return null;
}

/** 给 `modelIcon` 用的真实模型 ID：去掉路由，自定义模型 `custom:<供应商>:<模型>` 也去掉前缀。 */
export function modelIconName(value: string): string {
  const model = parseModelValue(value)?.model ?? value;
  return /^custom:[^:]+:(.+)$/.exec(model)?.[1] ?? model;
}

export const isModelOption = (option: AcpConfigOption) => option.id === "model" || option.category === "model";
export const isEffortOption = (option: AcpConfigOption) => option.id === "thought_level" || option.id === "reasoning_effort" || option.category === "thought_level";
export const findModelOption = (options: readonly AcpConfigOption[]) => options.find(isModelOption);
export const findEffortOption = (options: readonly AcpConfigOption[]) => options.find(isEffortOption);

const codaRouteTitles = { coda: "Coda 账号模型", "coda-custom": "Coda 自定义模型" } as const;
const ownTitles: Record<AcpVendor, string> = {
  agy: "Antigravity 自带",
  dsh: "DeepSeek Harness 自带",
  codex: "Codex 自带",
};
export const codaMergedTitle = "Coda 模型";

export type ModelBlock = {
  reason: string;
  /** 能由用户自己解决时给入口：登录 Coda 账号、去设置添加供应商、登录 Codex。 */
  action?: "login" | "providers" | "loginCodex";
};
export type ModelRow = {
  choice: AcpConfigChoice;
  /** 当前所选模型已不在 Coda 目录里（`dsh` 保留选择并把它排在分组最前）。 */
  stale: boolean;
  /** 只因「当前所选」被兜底塞进列表、实际未必可用（见 `unverifiedOwnGroup`）：照常显示，但不算「有可用模型」。 */
  unverified?: boolean;
};
export type ModelSection = {
  key: string;
  title: string;
  /** 自带模型：`dsh` 给的分组名。 */
  caption?: string;
  /** Coda 分区不可用时的原因；分区置灰。 */
  block?: ModelBlock;
  rows: ModelRow[];
};

const pluginReasons: Record<Exclude<AcpRouterStatus["state"], "connected">, string> = {
  pending: "模型路由插件正在连接，稍后会出现 Coda 模型",
  notLoaded: "模型路由插件没有连上 Coda，Coda 模型暂不可用",
  disabled: "当前环境没有 Coda 模型桥，Coda 模型暂不可用",
};

/** 插件没连上时整体不可用的原因；已连上返回空串。 */
export function pluginBlockReason(router: AcpRouterStatus | undefined): string {
  return router && router.state !== "connected" ? pluginReasons[router.state] : "";
}

/** 单条 Coda 路由的可用性：可用返回 null。 */
export function routeBlock(route: AcpRouterRoute | undefined): ModelBlock | null {
  if (!route) return { reason: "路由没有注册，Coda 模型暂不可用" };
  if (route.collision) return { reason: "你的配置里已有同名路由，Coda 模型让位给它了" };
  if (!route.registered) return { reason: "路由没有注册成功，Coda 模型暂不可用" };
  if (route.models > 0) return null;
  if (route.reason === "notLoggedIn") return { reason: "未登录 Coda 账号", action: "login" };
  if (route.reason === "noProviders") return { reason: "还没有自定义供应商", action: "providers" };
  return { reason: "暂时取不到模型目录，稍后再试" };
}

// 未登录 DeepSeek 时，`dsh` 官方分组本是空的，却会因「当前所选」被塞进一项（切到别的模型后消失）：
// 这个分组只有这一项且正是当前所选时，无法确认它真的能用。
const unverifiedOwnGroup = "deepseek-official";

/**
 * 按来源分区：注册成功的 `coda` / `coda-custom` 路由归「Coda 账号模型」「Coda 自定义模型」（不可用时置灰并写原因），
 * 其余（含撞名后用户自己的同名路由）归「DeepSeek Harness 自带」，按 `dsh` 给的分组名再分。
 * 没有路由插件状态（`router` 为空）时只有自带分区。
 */
export function groupModelChoices(
  option: AcpConfigOption,
  router: AcpRouterStatus | undefined,
  vendor: AcpVendor = "dsh",
  codexLoginNeeded = false,
): ModelSection[] {
  const ownTitle = ownTitles[vendor];
  const sections: ModelSection[] = [];
  const claimed = new Set<AcpConfigChoice>();
  if (router && router.state !== "connected") {
    sections.push({ key: "coda", title: codaMergedTitle, block: { reason: pluginBlockReason(router) }, rows: [] });
  } else if (router) {
    for (const id of ["coda", "coda-custom"] as const) {
      const route = router.routes.find(item => item.id === id);
      const block = routeBlock(route);
      const usable = Boolean(route?.registered && !route.collision);
      const choices = usable ? option.options.filter(choice => choice.group === id) : [];
      // 目录里没有、但保留的所选模型：选项数比路由上报的模型数多，多出来的就是它。
      const hasExtra = usable && route ? choices.length > route.models : false;
      for (const choice of choices) claimed.add(choice);
      if (!block && !choices.length) continue;
      sections.push({
        key: id,
        title: codaRouteTitles[id],
        block: block ?? undefined,
        rows: choices.map(choice => ({ choice, stale: hasExtra && choice.value === option.currentValue })),
      });
    }
  }
  const own = new Map<string, ModelSection>();
  for (const choice of option.options) {
    if (claimed.has(choice)) continue;
    const group = choice.group ?? "";
    let section = own.get(group);
    if (!section) {
      section = { key: `own:${group}`, title: ownTitle, caption: choice.groupName || choice.group || undefined, rows: [] };
      own.set(group, section);
    }
    section.rows.push({ choice, stale: false });
  }
  if (vendor === "dsh") {
    for (const section of own.values()) {
      const [only] = section.rows;
      if (section.rows.length === 1 && only && section.key === `own:${unverifiedOwnGroup}` && only.choice.value === option.currentValue) {
        only.unverified = true;
      }
    }
  }
  if (vendor === "codex" && codexLoginNeeded) {
    const codexBlock: ModelBlock = { reason: "未登录 Codex 账号", action: "loginCodex" };
    const existingOwn = own.get("codex");
    if (existingOwn) {
      existingOwn.block = codexBlock;
      for (const row of existingOwn.rows) row.stale = true;
    } else {
      own.set("codex", { key: "own:codex", title: ownTitle, block: codexBlock, rows: [] });
    }
  }
  sections.push(...own.values());
  return sections;
}

/** 有没有能选的模型：自带分区的模型，或可用 Coda 分区里不算「已不在目录」的模型（只因当前所选被塞进来的不算）。 */
export function hasUsableModel(sections: readonly ModelSection[]): boolean {
  return sections.some(section => !section.block && section.rows.some(row => !row.stale && !row.unverified));
}

/** 「没有可用模型」引导卡该给哪些入口。 */
export function noModelHints(router: AcpRouterStatus | undefined) {
  const pluginReason = pluginBlockReason(router);
  const actionOf = (id: "coda" | "coda-custom") => (pluginReason ? undefined : routeBlock(router?.routes.find(item => item.id === id))?.action);
  return { pluginReason, login: actionOf("coda") === "login", providers: actionOf("coda-custom") === "providers" };
}

export type RememberedChoice = { model?: string; effort?: string };
const memoryKey = (directory: string, vendor: AcpVendor = "dsh") => `coda.harness.${vendor}.model:${directory}`;

/** 按供应商与工程目录记住的模型（值原样保存）与强度；读不到或存储不可用返回空。 */
export function readRememberedChoice(directory: string, vendor: AcpVendor = "dsh"): RememberedChoice | null {
  if (!directory) return null;
  try {
    const parsed: unknown = JSON.parse(globalThis.localStorage?.getItem(memoryKey(directory, vendor)) ?? "null");
    if (!parsed || typeof parsed !== "object") return null;
    const { model, effort } = parsed as RememberedChoice;
    return {
      model: typeof model === "string" && model ? model : undefined,
      effort: typeof effort === "string" && effort ? effort : undefined,
    };
  } catch {
    return null;
  }
}

export function writeRememberedChoice(directory: string, choice: RememberedChoice, vendor: AcpVendor = "dsh") {
  if (!directory) return;
  try {
    globalThis.localStorage?.setItem(memoryKey(directory, vendor), JSON.stringify({ model: choice.model, effort: choice.effort }));
  } catch {
    // 存储不可用时只在本次生效。
  }
}
