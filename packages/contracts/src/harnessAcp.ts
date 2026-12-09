// Coda Harness 外部 ACP 内核（`/api/harness/acp/*`，首期官方 `agy acp`）前后端共用契约，
// 与 `crates/codaHarness/src/acp/api.rs` 逐字段对应。

export const harnessAcpApiBase = "/api/harness/acp";

/** 中栏内核：内置 Coda、本机外部 ACP（`agy`）、远程 Claude Code / Antigravity 原版 TUI（`tui:claudeCode` / `tui:agy`，设计 harnessTermViewDesign §6.1）。 */
export type HarnessKernelId = "codacli" | "acp:agy" | "tui:claudeCode" | "tui:agy";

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
  available: boolean;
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
  /** 完全访问：agy 以 `--dangerously-skip-permissions` 运行（`A-D12`，默认关闭，主人确认后才开）。 */
  fullAccess: boolean;
  configuredPath: string;
  promptCapabilities: AcpPromptCapabilities;
  capabilities?: AcpAgentCapabilities;
};

export type AcpSettingsUpdateRequest = {
  agyPath?: string;
  sandbox?: boolean;
  remoteToolkit?: boolean;
  workspaceToolkit?: boolean;
  browserToolkit?: boolean;
  fullAccess?: boolean;
};

export type AcpAuthResponse = {
  ok: boolean;
  status: AcpStatusResponse;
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
  diffs?: AcpDiffBlock[];
  locations?: string[];
  locationDetails?: AcpLocation[];
  media?: AcpMediaBlock[];
  resourceLinks?: AcpResourceLink[];
  terminalIds?: string[];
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

/** 外部账号额度快照（本地 ACP `acp:agy`、远程 `tui:agy` 与远程 `tui:claudeCode` 共用，仅驻留内存不落盘）。 */
export type HarnessAccountQuota = {
  source: "acp:agy" | "tui:agy" | "tui:claudeCode" | string;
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

export type AcpMessagePart =
  | { type: "text"; text: string }
  /** `startedAt` / `endedAt` 只在前端实时收流时记下（毫秒），用来显示思考用时；回放的历史没有。 */
  | { type: "thinking"; text: string; startedAt?: number; endedAt?: number }
  | { type: "tool"; tool: AcpToolCall }
  | { type: "media"; media: AcpMediaBlock }
  | { type: "resourceLink"; link: AcpResourceLink };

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
    }
  | { type: "acp.turn.start"; sessionId: string; userMessage?: AcpMessage }
  | { type: "acp.turn.text"; sessionId: string; delta: string }
  | { type: "acp.turn.thinking"; sessionId: string; delta: string }
  | { type: "acp.turn.part"; sessionId: string; part: AcpMessagePart }
  | { type: "acp.turn.tool"; sessionId: string; tool: AcpToolCall }
  | { type: "acp.turn.done"; sessionId: string; stopReason: string; usage?: AcpUsage }
  | { type: "acp.turn.error"; sessionId: string; message: string; code?: string }
  | { type: "acp.permission.requested"; permission: AcpPermissionRequest }
  | { type: "acp.permission.resolved"; sessionId: string; requestId: string; optionId?: string; cancelled: boolean }
  | { type: "acp.elicit.requested"; elicit: AcpElicitRequest }
  | { type: "acp.elicit.resolved"; sessionId: string; requestId: string; action: string };
