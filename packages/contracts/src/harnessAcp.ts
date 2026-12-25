// Coda Harness 外部内核（`/api/harness/acp/*`，按供应商接入：官方 `agy acp`、DeepSeek Harness `dsh` 与本机 Codex `codex app-server`）前后端共用契约，
// 与 `crates/codaHarness/src/acp/api.rs` 逐字段对应。
import type { TrajectoryLane } from "./agent/toolCalls";

export type { TrajectoryLane };

export const harnessAcpApiBase = "/api/harness/acp";

/** 外部内核供应商：每个供应商一个后端中枢、一条事件流；所有 `/api/harness/acp/*` 请求用查询参数 `vendor` 选中枢，缺省 `agy`。 */
export type AcpVendor = "agy" | "dsh" | "codex";

/** 中栏内核：内置 Coda、本机外部内核（`agy` / `dsh` / `codex`，内核标识为 `acp:<供应商>`）、远程 Claude Code / Antigravity 原版 TUI（`tui:claudeCode` / `tui:agy`，设计 harnessTermViewDesign §6.1）。 */
export type HarnessKernelId = "codacli" | "acp:agy" | "acp:dsh" | "acp:codex" | "tui:claudeCode" | "tui:agy" | "tui:codex";

/** 供应商能力：中栏据此显示或隐藏部件（回放、回合中追加输入、模式菜单、计划、提问表单、分叉、额度、认证）。 */
export type AcpVendorFeatures = {
  /** `session/load` 回放历史（`agy` 有；`dsh` 无，改读会话日志）。 */
  replay: boolean;
  /** 回合进行中追加输入（Steering）。 */
  steering: boolean;
  /** 会话模式 / 权限预设菜单。 */
  modes: boolean;
  plan: boolean;
  /** 提问表单。 */
  elicit: boolean;
  fork: boolean;
  /** 账号额度。 */
  usage: boolean;
  /** 认证 / 退出登录。 */
  auth: boolean;
  /** 打开旧会话时由 Coda 读日志投影（`dsh`）。 */
  historyLog: boolean;
};

/** 供应商版本校验（只有 `dsh` 有）：不在支持版本表内时后端拒绝启动，状态里照常带这一项。 */
export type AcpVersionCheck = {
  /** `dsh --version` 的结果。 */
  current: string;
  supported: boolean;
  /** 支持版本表，新在前。 */
  verified: string[];
};

/** 模型路由插件注册的一条路由（`dsh` 会话才有）。 */
export type AcpRouterRoute = {
  id: "coda" | "coda-custom";
  /** 插件注册这条路由成功。 */
  registered: boolean;
  /** 用户配置里已有同名路由。 */
  collision: boolean;
  /** 当前目录里这条路由的模型数。 */
  models: number;
  /** 模型数为 0 时的原因。 */
  reason?: "notLoggedIn" | "noProviders" | "unavailable";
};

/** 模型路由插件状态（`dsh` 会话才有）。 */
export type AcpRouterStatus = {
  /** `disabled`：宿主没有模型桥。 */
  state: "connected" | "pending" | "notLoaded" | "disabled";
  routes: AcpRouterRoute[];
};

export type AcpAuthState = "unknown" | "authenticated" | "authRequired";

export type AcpAuthMethod = {
  id: string;
  name: string;
  description?: string;
};

export type AcpConfigChoice = {
  value: string;
  name: string;
  description?: string;
  /** `dsh` 的模型选项按路由分组（后端把 ACP 的分组选项展平）：路由 id，如 `coda` / `coda-custom` / `deepseek-official` / 用户路由。 */
  group?: string;
  /** `dsh` 给出的分组显示名。 */
  groupName?: string;
};

export type AcpConfigOption = {
  id: string;
  name: string;
  category?: string;
  currentValue: string;
  options: AcpConfigChoice[];
};

export type AcpSlashCommand = {
  name: string;
  hint?: string;
  description?: string;
};

export type AcpTierInfo = {
  name: string;
  id?: string;
};

export type AcpPromptCapabilities = {
  image: boolean;
  audio?: boolean;
  audioModels?: string[];
  embeddedContext: boolean;
};

export type AcpAgentCapabilities = {
  fork: boolean;
  additionalDirectories: boolean;
  logout: boolean;
  autoReview: boolean;
};

export type AcpPlanStatus = "pending" | "in_progress" | "done" | "skipped" | "failed";

export type AcpPlanEntry = {
  title: string;
  status: AcpPlanStatus | string;
  priority?: "high" | "medium" | "low" | string;
};

export type AcpContextUsage = {
  used: number;
  size: number;
  costAmount?: number;
  costCurrency?: string;
};

export type AcpLocation = {
  path: string;
  line?: number;
};

export type AcpMediaBlock = {
  kind: "image" | "audio" | string;
  mimeType: string;
  data: string;
};

export type AcpResourceLink = {
  uri: string;
  name: string;
  title?: string;
  mimeType?: string;
  description?: string;
};

export type AcpStatusResponse = {
  /** 本状态所属的供应商（同一供应商的事件流与状态一一对应）。 */
  vendor: AcpVendor;
  vendorFeatures: AcpVendorFeatures;
  available: boolean;
  /** 供应商可执行文件的路径与版本（两种供应商都填；`agy` 同时保留 `agyPath` / `agyVersion`）。 */
  binaryPath?: string;
  binaryVersion?: string;
  /** 版本校验（`dsh` 才有）。 */
  versionCheck?: AcpVersionCheck;
  agyPath?: string;
  agyVersion?: string;
  agentName?: string;
  agentVersion?: string;
  launchArgs: string[];
  connected: boolean;
  authState: AcpAuthState;
  authMethods: AcpAuthMethod[];
  tier?: AcpTierInfo;
  error?: string;
  errorCode?: string;
  sandbox: boolean;
  /** 新建与载入的会话是否注入 Harness 远程工具包（`A-D11`，默认开启）。 */
  remoteToolkit: boolean;
  /** 新建与载入的会话是否注入 Coda for Work 协作空间工具包（workWorkspaceToolkitDesign §6，默认开启）。 */
  workspaceToolkit: boolean;
  /** 新建与载入的会话是否注入 Coda 受控浏览器工具包（`coda-browser`，默认开启）。 */
  browserToolkit?: boolean;
  /** 完全访问：agy 以 `--dangerously-skip-permissions` 运行（`A-D12`，默认关闭，主人确认后才开）；`dsh` 为权限预设 `danger-full-access`。 */
  fullAccess: boolean;
  /** `dsh` 记住的非完全访问权限预设；缺省沿用 `dsh` 的默认。 */
  preset?: string;
  /** 设置里手填的可执行文件路径（`agy` 为 `agyPath`，`dsh` 为 `path`）。 */
  configuredPath: string;
  promptCapabilities: AcpPromptCapabilities;
  capabilities?: AcpAgentCapabilities;
};

export type AcpSettingsUpdateRequest = {
  agyPath?: string;
  /** 通用可执行文件路径（`dsh` 用；`agy` 继续用 `agyPath`）。 */
  path?: string;
  /** `dsh` 记住的非完全访问权限预设；空字符串表示沿用 `dsh` 默认。 */
  preset?: string;
  sandbox?: boolean;
  remoteToolkit?: boolean;
  workspaceToolkit?: boolean;
  browserToolkit?: boolean;
  fullAccess?: boolean;
};

export type AcpAuthResponse = {
  ok: boolean;
  status: AcpStatusResponse;
  /** 浏览器 OAuth 登录链接（Codex ChatGPT 登录由前端经宿主打开）。 */
  authUrl?: string;
  /** 设备码登录一次性码（Codex Device Code）。 */
  userCode?: string;
  /** 设备码登录验证链接（Codex Device Code）。 */
  verificationUrl?: string;
};

export type AcpSessionSummary = {
  sessionId: string;
  cwd: string;
  title: string;
  updatedAt: string;
  running: boolean;
  /** 没有进行中的回合，但 agy 还有后台命令在跑或自己在接着输出。 */
  background: boolean;
};

export type AcpListSessionsRequest = {
  directory: string;
  /** 可选返回条数上限（左栏首屏默认传 10，点击展开后再拉取更多）。 */
  limit?: number;
};

export type AcpListSessionsResponse = {
  sessions: AcpSessionSummary[];
  /** 当前目录下是否仍有更多未展开的可读（或待探测）会话。 */
  hasMore?: boolean;
};

export type AcpPermissionOption = {
  optionId: string;
  name: string;
  kind: string;
};

export type AcpDiffBlock = {
  path: string;
  oldText?: string;
  newText: string;
};

export type AcpToolCall = {
  toolCallId: string;
  name: string;
  title: string;
  kind: string;
  status: string;
  args: unknown;
  output?: string;
  /** 输出的原始总长（UTF-16 单位，即 JS 字符串长度），流式追加或省略过中间部分时才有；缺省即 `output` 的长度。 */
  outputLength?: number;
  diffs?: AcpDiffBlock[];
  locations?: string[];
  locationDetails?: AcpLocation[];
  media?: AcpMediaBlock[];
  resourceLinks?: AcpResourceLink[];
  terminalIds?: string[];
  /** 后端分类的语义轨道类别。 */
  lane?: TrajectoryLane;
  /** 后端记录的开始时间戳（Unix ms）。 */
  startedAt?: number;
  /** 后端记录的结束时间戳（Unix ms）。 */
  endedAt?: number;
};

export type AcpPermissionRequest = {
  requestId: string;
  sessionId: string;
  toolCallId: string;
  toolName: string;
  title: string;
  kind: string;
  args: unknown;
  diffs?: AcpDiffBlock[];
  options: AcpPermissionOption[];
  /** 本会话经注入的远程工具包读过远端不可信内容：卡片标出提示，「总是允许」类选项已去掉（`T-D10`）。 */
  tainted?: boolean;
};

export type AcpElicitRequest = {
  requestId: string;
  sessionId: string;
  /** 提问所属的工具调用（`agy` 的 ask_question）。 */
  toolCallId?: string;
  message: string;
  /** ACP 表单提问的 `requestedSchema`：扁平对象，属性为字符串、数字、布尔、单选（`enum` / `oneOf`）与多选数组。 */
  schema?: unknown;
};

export type AcpUsage = {
  inputTokens: number;
  outputTokens: number;
  cachedReadTokens: number;
  cachedWriteTokens: number;
  thoughtTokens: number;
  totalTokens: number;
};

/** 单个外部账号额度时间窗（与 `crates/codaHarness/src/quota.rs` 逐字段对应）。 */
export type HarnessQuotaBucket = {
  id: string;
  name: string;
  /** `"5h"` | `"weekly"` | `"extra"` | `"other"` */
  window: "5h" | "weekly" | "extra" | "other" | string;
  /** 剩余比例 `0..1`（停用时缺省）。 */
  remainingFraction?: number;
  /** 已用百分比 `0..100`（停用时缺省）。 */
  usedPercent?: number;
  /** ISO 8601 重置时间（`agy usage --json` 提供）。 */
  resetTime?: string;
  /** 人类可读的重置时间说明（Claude Code `/usage` 面板提供）。 */
  resetText?: string;
  description?: string;
  disabled?: boolean;
};

/** 一组共享额度池的模型分组。 */
export type HarnessQuotaGroup = {
  name: string;
  description?: string;
  buckets: HarnessQuotaBucket[];
};

/** 外部账号额度快照（本地 `acp:agy` / `acp:codex`、远程 `tui:agy` 与远程 `tui:claudeCode` 共用，仅驻留内存不落盘）。 */
export type HarnessAccountQuota = {
  source: "acp:agy" | "acp:codex" | "tui:agy" | "tui:claudeCode" | string;
  tier?: string;
  authMethod?: string;
  description?: string;
  notice?: string;
  groups: HarnessQuotaGroup[];
  rawLines?: string[];
  fetchedAt: number;
  cached?: boolean;
};

export type AcpMessageAttachment = {
  kind: string;
  name: string;
  path?: string;
  mimeType?: string;
};

/**
 * `live` 只在前端出现：`dsh` 还没定稿的实时块（`<attempt>:<block>`，见 `acp.live.*`），总排在消息末尾；
 * 定稿一致时去掉标记原地转正，作废时整体移除。
 */
export type AcpMessagePart =
  | { type: "text"; text: string; live?: string }
  /** `startedAt` / `endedAt` 只在前端实时收流时记下（毫秒），用来显示思考用时；回放的历史没有。 */
  | { type: "thinking"; text: string; startedAt?: number; endedAt?: number; live?: string }
  | { type: "tool"; tool: AcpToolCall; live?: string }
  | { type: "media"; media: AcpMediaBlock; live?: never }
  | { type: "resourceLink"; link: AcpResourceLink; live?: never };

export type AcpMessage = {
  id: string;
  role: "user" | "assistant";
  text: string;
  parts?: AcpMessagePart[];
  attachments?: AcpMessageAttachment[];
  createdAt: number;
};

export type AcpSessionDetail = {
  sessionId: string;
  directory: string;
  title: string;
  running: boolean;
  /** 同 `AcpSessionSummary.background`。 */
  background: boolean;
  configOptions: AcpConfigOption[];
  commands: AcpSlashCommand[];
  tier?: AcpTierInfo;
  messages: AcpMessage[];
  pendingPermissions: AcpPermissionRequest[];
  pendingElicitations: AcpElicitRequest[];
  usage?: AcpUsage;
  contextUsage?: AcpContextUsage;
  plan?: AcpPlanEntry[];
  focus?: string;
  stopReason?: string;
  /** 其他 Codex 进程占用写入权，当前仅回放历史。 */
  codexWriterBusy?: boolean;
  /** 模型路由插件状态（`dsh` 会话才有）。 */
  router?: AcpRouterStatus;
  /** 本会话经 `coda-browser` 工具包（含子代理调用）当前关联的受控浏览器会话 ID。 */
  browserSessionId?: string;
  /** 正在生成、还没定稿的实时内容（`dsh`）；接在最后一条助手消息之后显示。 */
  live?: AcpLiveTail;
};

/** 实时块：思考、正文，或正在生成参数的工具调用（`text` 是参数 JSON 的已到部分）。 */
export type AcpLiveKind = "thinking" | "text" | "tool";

export type AcpLiveBlock = {
  block: number;
  kind: AcpLiveKind;
  text: string;
  toolCallId?: string;
  toolName?: string;
};

/** 一次生成里还没定稿的块。 */
export type AcpLiveTail = {
  attempt: string;
  blocks: AcpLiveBlock[];
};

export type AcpPromptAttachment =
  | { type: "image"; data: string; mimeType: string; name?: string }
  | { type: "audio"; data: string; mimeType: string; name?: string }
  | { type: "file"; path: string };

export type AcpPromptResponse = {
  accepted: boolean;
  steered: boolean;
};

export type AcpSetConfigResponse = {
  configOptions: AcpConfigOption[];
};

export type AcpStreamEvent =
  | { type: "hello"; streamId: string }
  | { type: "acp.status"; status: AcpStatusResponse }
  | {
      type: "acp.session.updated";
      sessionId: string;
      title?: string;
      configOptions?: AcpConfigOption[];
      commands?: AcpSlashCommand[];
      running?: boolean;
      usage?: AcpUsage;
      contextUsage?: AcpContextUsage;
      plan?: AcpPlanEntry[];
      focus?: string;
      background?: boolean;
      router?: AcpRouterStatus;
      /** 受控浏览器会话 ID 变化（空串表示已关闭清空）。 */
      browserSessionId?: string;
    }
  | { type: "acp.codex.goal"; sessionId: string; goal: CodexActionResult["goal"] }
  | { type: "acp.turn.start"; sessionId: string; promptId?: string; userMessage?: AcpMessage }
  | { type: "acp.turn.text"; sessionId: string; delta: string }
  | { type: "acp.turn.thinking"; sessionId: string; delta: string }
  | { type: "acp.turn.part"; sessionId: string; part: AcpMessagePart }
  | { type: "acp.turn.tool"; sessionId: string; tool: AcpToolCall }
  /** 工具输出增量：`offset` 是这段之前的输出总长，与已有总长对不上即漏收，重新载入会话；输出过长时改发省略过的完整 `acp.turn.tool`。 */
  | { type: "acp.turn.toolOutput"; sessionId: string; toolCallId: string; offset: number; delta: string }
  /** 实时块增量：同一 `attempt` + `block` 依次拼接，块还没有时新建。 */
  | {
      type: "acp.live.delta";
      sessionId: string;
      attempt: string;
      block: number;
      kind: AcpLiveKind;
      delta: string;
      toolCallId?: string;
      toolName?: string;
    }
  /** 实时块与定稿一致：原地转正。 */
  | { type: "acp.live.commit"; sessionId: string; attempt: string; block: number }
  /** 这次生成剩下的实时块作废：整体移除。 */
  | { type: "acp.live.drop"; sessionId: string; attempt: string }
  | { type: "acp.turn.done"; sessionId: string; stopReason: string; usage?: AcpUsage }
  | { type: "acp.turn.error"; sessionId: string; message: string; code?: string }
  | { type: "acp.permission.requested"; permission: AcpPermissionRequest }
  | { type: "acp.permission.resolved"; sessionId: string; requestId: string; optionId?: string; cancelled: boolean }
  | { type: "acp.elicit.requested"; elicit: AcpElicitRequest }
  | { type: "acp.elicit.resolved"; sessionId: string; requestId: string; action: string };

export type CodexReviewTarget =
  | { type: "uncommittedChanges" }
  | { type: "baseBranch"; branch: string }
  | { type: "commit"; sha: string }
  | { type: "custom"; instructions: string };

export type CodexAction =
  | { action: "review"; target: CodexReviewTarget }
  | { action: "compact" | "archive" | "turns" | "goal" | "clearGoal" | "plugins" | "hooks" | "reloadMcp" }
  | { action: "mcp" | "processes"; cursor?: string }
  | { action: "threads"; list: "history" | "archived" | "agents"; query?: string; cursor?: string }
  | { action: "rename"; name: string }
  | { action: "restore"; threadId: string }
  | { action: "revert"; before: string; latest: string }
  | { action: "setGoal"; objective: string; budget?: number }
  | { action: "changeGoal"; status: "active" | "paused" | "complete" }
  | { action: "terminate"; process: string };

export type CodexItem = {
  id?: string;
  sessionId?: string;
  name: string;
  detail?: string;
  model?: string;
  installed?: boolean;
  enabled?: boolean;
  active?: boolean;
  count?: number;
};

export type CodexActionResult = {
  items?: CodexItem[];
  nextCursor?: string | null;
  latest?: string;
  legacy?: boolean;
  goal?: {
    objective: string;
    status: "active" | "paused" | "complete" | "blocked" | "usageLimited" | "budgetLimited";
    tokenBudget?: number | null;
    tokensUsed: number;
    timeUsedSeconds: number;
  } | null;
};
