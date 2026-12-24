// Coda Harness 远程 VPS（`/api/harness/remote/*`）前后端共用契约，与 `crates/codaHarness/src/remote/api.rs` 逐字段对应。
// H1a-1 覆盖主机档案、连接认证、普通 PTY 终端与单条多路复用事件流；H1a-2 追加 tmux 持久会话、单跳跳板、
// 文件与截图上传、本机端口转发与远端痕迹；后续阶段只追加字段与路由（见 docs/harnessRemoteDesign.md）。

export const harnessRemoteApiBase = "/api/harness/remote";

/** 认证方式：本机 ssh-agent / 本机私钥文件 / 导入钥匙串的私钥 / 密码；keyboard-interactive 在连接时按服务器要求弹窗作答。 */
export type HarnessRemoteAuthKind = "agent" | "keyFile" | "vaultKey" | "password";

/** 新建终端的持久化偏好：`ask` 每次按探针结果弹确认；`tmux` / `plain` 为「记住此主机的选择」。 */
export type HarnessRemotePersistencePreference = "ask" | "tmux" | "plain";

/** 主机档案（非机密字段；凭据只在系统钥匙串，绝不回传明文）。 */
export interface HarnessRemoteHost {
  /** 小写十六进制，16 位。 */
  hostId: string;
  alias: string;
  host: string;
  port: number;
  username: string;
  authKind: HarnessRemoteAuthKind;
  /** `keyFile` 时的本机私钥路径。 */
  keyPath?: string;
  /** 钥匙串中已有该主机的凭据（`vaultKey` 私钥正文、`keyFile` 口令或 `password` 密码）。 */
  hasSecret: boolean;
  defaultRemoteDir?: string;
  /** 已确认的主机公钥，如 `SHA256:...`；未确认时缺省。 */
  fingerprint?: string;
  /** `ProxyJump`：经另一台已保存主机连接（指向直接前驱，沿链上溯最多 4 跳）。 */
  jumpHostId?: string;
  persistencePreference: HarnessRemotePersistencePreference;
  /** 终端空闲多少分钟后自动结束（`0` 为不自动结束；未设置时为缺省 120）。 */
  idleCloseMinutes: number;
}

/** 空闲自动结束的缺省分钟数与可设置范围（`0` 为不自动结束）。 */
export const harnessRemoteIdleCloseDefault = 120;
export const harnessRemoteIdleCloseMin = 10;
export const harnessRemoteIdleCloseMax = 7 * 24 * 60;

/** 新增主机，或 PATCH 时的可选字段。 */
export interface HarnessRemoteHostInput {
  alias: string;
  host: string;
  port: number;
  username: string;
  authKind: HarnessRemoteAuthKind;
  keyPath?: string;
  /** 只写：`vaultKey` 私钥正文 / `keyFile` 口令 / `password` 密码；PATCH 时缺省表示保持原值。 */
  secret?: string;
  defaultRemoteDir?: string;
  jumpHostId?: string;
  persistencePreference?: HarnessRemotePersistencePreference;
  /** `0` 或 `harnessRemoteIdleCloseMin`～`harnessRemoteIdleCloseMax`。 */
  idleCloseMinutes?: number;
}

export interface HarnessRemoteHostPatch extends Partial<HarnessRemoteHostInput> {
  /** 删除钥匙串中已保存的凭据。 */
  clearSecret?: boolean;
  /** 移除已确认的指纹（如 VPS 重装），下次连接重新确认。 */
  forgetFingerprint?: boolean;
  /** 去掉跳板，改为直连。 */
  clearJumpHost?: boolean;
}

export type HarnessRemoteConnectionStatus = "disconnected" | "connecting" | "connected" | "reconnecting" | "failed";

/** 主机连接状态。 */
export interface HarnessRemoteHostState {
  hostId: string;
  status: HarnessRemoteConnectionStatus;
  /** 失败或重连原因（不含凭据）。 */
  error?: string;
  /** 当前占用的终端数与观测到的服务端会话上限（`0` 表示未受限/尚未观测到上限；客户端不对终端数设硬上限，遇服务端拒绝时记录作后台退让参考）。 */
  sessionsUsed: number;
  sessionsLimit: number;
  /** 最近一次 keepalive 往返延迟。 */
  rttMs?: number;
}

/** `GET /hosts` */
export interface HarnessRemoteHostList {
  hosts: HarnessRemoteHost[];
  states: HarnessRemoteHostState[];
}

/** `~/.ssh/config` 导入候选（只读解析，从不回写该文件）。 */
export interface HarnessRemoteImportEntry {
  alias: string;
  host: string;
  port: number;
  /** 配置未写 `User` 且读不到本机登录名时为空串（该条目不能导入）。 */
  username: string;
  keyPath?: string;
  proxyJump?: string;
  /** 已有同名别名的主机档案。 */
  exists: boolean;
  /** 已存在的同名主机与配置当前导入结果的差异；缺省表示一致。 */
  changes?: HarnessRemoteImportChange[];
}

/**
 * 可从 `~/.ssh/config` 同步到已有主机的字段：`keyPath` 的空串表示 ssh-agent（只比对 ssh-agent / 本机私钥文件两种认证），
 * `jump` 为按连接顺序以 ` → ` 连接的跳板别名，空串表示直连。
 */
export type HarnessRemoteImportField = "host" | "port" | "username" | "keyPath" | "jump";

export interface HarnessRemoteImportChange {
  field: HarnessRemoteImportField;
  from: string;
  to: string;
}

/** `POST /hosts/import`：`{}` 返回预览；`{ aliases, updates }` 导入所选新条目、按配置更新所选已有主机，再返回最新预览。 */
export interface HarnessRemoteImportPreview {
  entries: HarnessRemoteImportEntry[];
  /** 未支持的块与指令（如 `Match`、无法读取的文件、`HostKeyAlias`），供用户知悉：块与读取问题逐条列出，指令按名字汇总为一行并附出现位置；Harness 已有等效内置行为的指令（保活、`IdentitiesOnly` 等）不列。 */
  unsupported: string[];
  /** 本次导入或更新未成功的条目及原因。 */
  failures?: string[];
}

export interface HarnessRemoteImportRequest {
  /** 要导入的新别名。 */
  aliases?: string[];
  /** 要按配置更新的已有别名（只应用预览中列出的差异）。 */
  updates?: string[];
}

/** `POST /hosts/:hostId/connect` 请求体。 */
export interface HarnessRemoteConnectRequest {
  /** 用户确认过的指纹；与本次服务器公钥一致时写入 knownHosts.json 并继续。 */
  trustFingerprint?: string;
  /** keyboard-interactive 续答。 */
  attemptId?: string;
  answers?: string[];
  /**
   * 已连接时先以 3 秒 keepalive 核实连接仍然可用，失效则转入自动重连并立即重试；正在自动重连时只立即触发下一次重试。
   * 两种情况都等这次重试有结果再应答，仍连不上返回错误、自动重连照常继续；其他状态按普通连接处理。
   * 前端在窗口重新可见、系统网络恢复时发送，使休眠或切换网络后秒级恢复。
   */
  verify?: boolean;
}

export interface HarnessRemotePrompt {
  text: string;
  echo: boolean;
}

/**
 * 连接结果：
 * - `connected`：已建立；
 * - `hostKeyUntrusted`：首次连接，需用户确认指纹后携带 `trustFingerprint` 重新请求；
 * - `prompt`：服务器要求 keyboard-interactive（提示文字来自服务器），携带 `attemptId` + `answers` 续答，答案不落盘。
 * 后两者的 `hostId` 是要确认或作答的主机：经跳板连接时可能是跳板链上尚未确认指纹或需要交互验证的那一跳
 * （最远的先来），确认与作答都发往该 `hostId`，它连上后再重新连接原主机，逐跳推进。
 * 指纹与已确认的不一致时不返回本结果，而是 `409 HOST_KEY_CHANGED` 硬阻断；失败信封的 `data.hostId` 是指纹变化的主机
 * （经跳板连接时可能是途经的一跳），可对它 `forgetFingerprint` 后重新连接原主机。
 */
export type HarnessRemoteConnectResult =
  | { state: "connected"; host: HarnessRemoteHostState }
  | {
      state: "hostKeyUntrusted";
      hostId: string;
      keyType: string;
      fingerprint: string;
      /** 与本机 `~/.ssh/known_hosts`（只读参考）的比对结果；记录不一致时同样以 `409 HOST_KEY_CHANGED` 硬阻断。 */
      knownHosts: "match" | "absent";
    }
  | { state: "prompt"; hostId: string; attemptId: string; name: string; instructions: string; prompts: HarnessRemotePrompt[] };

/** 终端启动内容：登录 shell，或在登录 shell 中直接运行远端 CLI（程序退出即终端结束）。 */
export type HarnessRemoteLaunch = "shell" | "claudeCode" | "codex" | "agy";

/** `plain`：普通 PTY，断线即结束；`tmux`：受管 `tmux -L coda-harness -f /dev/null` 会话，断线后自动接回。 */
export type HarnessRemotePersistence = "plain" | "tmux";

/** `reconnecting`：tmux 终端所在连接中断，重连后自动接回同一会话。 */
export type HarnessRemoteTerminalStatus = "starting" | "running" | "reconnecting" | "ended";

export interface HarnessRemoteTerminal {
  /** 小写十六进制，16 位。 */
  terminalId: string;
  hostId: string;
  title: string;
  launch: HarnessRemoteLaunch;
  persistence: HarnessRemotePersistence;
  cols: number;
  rows: number;
  status: HarnessRemoteTerminalStatus;
  exitCode?: number;
  /** Unix 毫秒。 */
  createdAt: number;
  /** `tmux` 时的受管会话名（含本机短标识）。 */
  sessionName?: string;
  /** 新建时的起始目录（接入已有会话或用默认目录时缺省）；当前目录以受管会话列表的 `cwd` 为准。 */
  cwd?: string;
  /**
   * CLI Agent 最近一次记录的工作目录（读自 Claude Code / Codex 会话记录，每轮结束时更新）。
   * Agent 用自己的工具进出工作树时进程目录不变，以此判断终端实际在哪个工作树；未识别 CLI 或尚未读到时缺省。
   */
  workDir?: string;
  /** 与 `workDir` 同一条记录里的 git 分支（Codex 只在会话开头记录，可能缺省）。 */
  workBranch?: string;
  /** CLI Agent 当前所在的会话 id（Claude Code / `agy` 已定位到的会话记录）；`/clear`、`/new`、`/resume` 换会话后随之变化，中栏据此重读会话索引。 */
  agentSessionId?: string;
  agent: HarnessRemoteAgent;
  control: HarnessRemoteControl;
  openedBy: HarnessRemoteOpenedBy;
}

/** 适配器（设计 §5.3）：按启动方式或前台进程识别，未识别为 `generic`（只读屏与原始按键）。 */
export type HarnessRemoteAdapter = "claudeCode" | "codex" | "agy" | "generic";

/** 远端 CLI 等待真人的对话框种类；`trust`、`signIn`、`permission` 上的确认类按键一律须主人授权卡。 */
export type HarnessRemoteDialogKind = "trust" | "signIn" | "onboarding" | "resume" | "permission" | "unknownDialog";

/** 适配器状态：`unknown` 为屏幕特征未能匹配（`generic` 恒为 `unknown`，结束后为 `ended`）。 */
export type HarnessRemoteAgentState = "starting" | "idle" | "working" | "awaitingHuman" | "unknown" | "ended";

export interface HarnessRemoteAgent {
  adapter: HarnessRemoteAdapter;
  state: HarnessRemoteAgentState;
  /** `awaitingHuman` 时的对话框种类。 */
  dialog?: HarnessRemoteDialogKind;
}

/**
 * 控制权（设计 §5.5）：`human` 我控制（默认）；`harness` Harness 接管中，`borrowed` 为单次借用发送期间。
 * 接管期间真人按任意键（`key` / `paste` 输入）或调用 `reclaim` 即收回，触发收回的那次输入不发往远端。
 */
export type HarnessRemoteControl =
  | { kind: "human" }
  | { kind: "harness"; goal: string; /** Unix 毫秒。 */ since: number; borrowed: boolean };

/** 终端由谁打开：`harness` 为本地 Harness 经授权开的新会话（侧边栏不抢焦点并加标记）。 */
export type HarnessRemoteOpenedBy = "human" | "harness";

/** `POST /terminals` */
export interface HarnessRemoteOpenTerminal {
  hostId: string;
  launch: HarnessRemoteLaunch;
  persistence?: HarnessRemotePersistence;
  cwd?: string;
  cols: number;
  rows: number;
  title?: string;
  /** 接入已存在的受管 tmux 会话（含其他电脑创建的）；须 `persistence: "tmux"`，此时忽略 `launch` 与 `cwd`。 */
  attachSession?: string;
  /** `launch: "claudeCode"` 时续接远端已有的会话（`claude --resume <id>`），缺省新建（`--session-id`）。 */
  resumeSession?: string;
  /** `launch: "claudeCode"`：本会话的模型（别名如 `opus` 或模型全名，`--model`）。 */
  model?: string;
  /** `launch: "claudeCode"`：本会话的思考强度（`--effort`）。 */
  effort?: HarnessCcEffort;
}

/** `DELETE /terminals/:terminalId?mode=`：`detach` 断开侧边栏、远端会话继续（tmux 默认）；`kill` 彻底结束远端会话并清理上传目录（普通终端只有此方式）。 */
export type HarnessRemoteCloseMode = "detach" | "kill";

/** `GET /terminals/:terminalId/history`：tmux 可见屏幕之上的历史（`capture-pane -e`，至多 50000 行），`data` 为 base64，行以 CRLF 结尾。 */
export interface HarnessRemoteHistory {
  data: string;
  lines: number;
}

/** `GET /terminals` */
export interface HarnessRemoteTerminalList {
  terminals: HarnessRemoteTerminal[];
}

/** 输入来源：只有 `key`、`paste` 计为真人输入（人机同控收回判定，H1b）。 */
export type HarnessRemoteInputOrigin = "key" | "paste" | "mouse" | "focus";

/** `POST /terminals/:terminalId/input`：同一终端同一时刻只有一个在途请求，期间输入合并进下一个。 */
export interface HarnessRemoteInput {
  /** 每终端单调递增；服务端按序去重。 */
  inputSeq: number;
  origin: HarnessRemoteInputOrigin;
  /** `utf8`：xterm `onData` 文本；`binary`：xterm `onBinary`，每个字符码即一个字节。 */
  encoding?: "utf8" | "binary";
  data: string;
}

export interface HarnessRemoteInputAck {
  /** 已写入 PTY 的最大 `inputSeq`。 */
  applied: number;
  /** 本次输入只用于从 Harness 收回控制权，未写入远端；其后的输入照常送达。 */
  reclaimed?: boolean;
}

/** `POST /terminals/:terminalId/reclaim`：真人收回控制权（侧边栏「收回」），返回 `HarnessRemoteTerminal`。 */

/** `POST /terminals/:terminalId/resize` */
export interface HarnessRemoteResize {
  cols: number;
  rows: number;
}

/** 受管 tmux 会话（`tmux -L coda-harness list-sessions`）。 */
export interface HarnessRemoteTmuxSession {
  name: string;
  /** Unix 毫秒。 */
  createdAt: number;
  lastActivity: number;
  /** 当前接入的客户端数（含其他电脑）。 */
  attachedClients: number;
  /** 会话名中的本机短标识与本机一致。 */
  local: boolean;
  /** 本机已有终端接入该会话。 */
  terminalId?: string;
  /** 活动窗格当前运行的命令。 */
  command?: string;
  /** 活动窗格的当前目录。 */
  cwd?: string;
  /** 已知的远端会话标题（来自中栏索引或受管 tmux 窗格的 CLI 标题），后台会话标签优先展示。 */
  title?: string;
}

/** `GET /hosts/:hostId/probe`：连接后的只读探针（不写文件、不改配置），供首次持久化确认弹窗使用。 */
export interface HarnessRemoteProbe {
  hostId: string;
  /** `uname -sm`。 */
  system: string;
  tmux: {
    installed: boolean;
    version?: string;
    /** 版本满足受管选项要求。 */
    usable: boolean;
  };
  /** 受管会话使用的终端类型（缺 `tmux-256color` 时回退）。 */
  terminfo: "tmux-256color" | "screen-256color";
  /** SSH 退出会结束用户进程且未开启 linger：tmux 也无法保活，弹窗说明并给出 `lingerCommand`。 */
  killsUserProcesses: boolean;
  lingerCommand?: string;
  /** 未安装 tmux 时按发行版给出的安装命令（用户可编辑并确认后在可见终端执行）。 */
  installCommand?: string;
  sessions: HarnessRemoteTmuxSession[];
}

/** `POST /terminals/:terminalId/files`：上传到远端并以粘贴方式插入路径（应用开启 bracketed paste 时包裹）。 */
export interface HarnessRemoteUploadRequest {
  /** 拖放得到的本机绝对路径（只限普通文件，单个上限 200 MiB）。 */
  paths?: string[];
  /** 粘贴的图片等内存内容，`data` 为 base64。 */
  blobs?: { name: string; data: string }[];
  /** 按住 Option / Alt：放进终端当前目录作为正式文件（不参与自动清理，仅 tmux 终端）。 */
  keep?: boolean;
  /** 上传后把远端路径粘贴进终端，默认 `true`。 */
  paste?: boolean;
}

export interface HarnessRemoteUploadedFile {
  name: string;
  remotePath: string;
  size: number;
}

export interface HarnessRemoteUploadResult {
  files: HarnessRemoteUploadedFile[];
}

/** 本机正向端口转发（`-L`，只绑定 `127.0.0.1`）。 */
export interface HarnessRemoteForward {
  forwardId: string;
  hostId: string;
  remoteHost: string;
  remotePort: number;
  localPort: number;
  /** `http://127.0.0.1:<localPort>/` */
  url: string;
  /** 当前经该转发的连接数。 */
  connections: number;
  createdAt: number;
}

/** `POST /hosts/:hostId/forwards` */
export interface HarnessRemoteForwardRequest {
  remotePort: number;
  /** 缺省 `127.0.0.1`（远端回环）。 */
  remoteHost?: string;
  /** 缺省优先与远端端口相同，被占用时由系统分配。 */
  localPort?: number;
}

/** `GET /hosts/:hostId/forwards` */
export interface HarnessRemoteForwardList {
  forwards: HarnessRemoteForward[];
}

/** 远端正在监听的 TCP 端口；同一端口的 IPv4 / IPv6 套接字已合并。 */
export interface HarnessRemoteListeningPort {
  port: number;
  /** 归一后的绑定地址，如 `127.0.0.1`、`0.0.0.0`、`::`。 */
  addresses: string[];
  /** 转发时连向的远端地址（作为 `HarnessRemoteForwardRequest.remoteHost`）。 */
  connectHost: string;
  /** 只绑定回环地址（只能从服务器本机访问，典型的开发服务）。 */
  loopbackOnly: boolean;
  /** 进程名；非 root 登录时只有自己的进程看得到。 */
  process?: string;
  pid?: number;
  /** 进程的工作目录（绝对路径）。 */
  cwd?: string;
}

/** `GET /hosts/:hostId/ports`：只读发现，不建立转发。 */
export interface HarnessRemoteListeningPortList {
  hostId: string;
  /** `ss`、`proc`；`none` 表示远端既没有 `ss` 也读不到 `/proc/net/tcp`，无法发现。 */
  method: "ss" | "proc" | "none";
  ports: HarnessRemoteListeningPort[];
  /** Unix 毫秒。 */
  scannedAt: number;
}

/** `GET /hosts/:hostId/footprint`：Coda 在远端 `${XDG_CACHE_HOME:-~/.cache}/coda-harness/` 与受管 tmux 的痕迹。 */
export interface HarnessRemoteFootprint {
  uploadsBytes: number;
  uploadsFiles: number;
  trashBytes: number;
  /** 可选远端助手 `agent/` 目录的占用（H2b）。 */
  agentBytes: number;
  managedSessions: number;
}

/** 可选远端助手的授权（H2b，每台主机一份）；`unset` 时不上传、不使用。 */
export type HarnessRemoteHelperConsent = "unset" | "allowed" | "declined";

/** 助手运行状态：`off` 未允许；`idle` 已允许但尚未启动；`active` 运行中；`fallback` 已回退无代理方案（见 `reason`）。 */
export type HarnessRemoteHelperState = "off" | "idle" | "active" | "fallback";

/** `GET /hosts/:hostId/helper`：授权、已部署版本、运行状态与回退原因（不触发上传或启动）。 */
export interface HarnessRemoteHelperStatus {
  hostId: string;
  consent: HarnessRemoteHelperConsent;
  state: HarnessRemoteHelperState;
  reason?: string;
  /** 远端架构（`x64` / `arm64`），连接并探测后才有。 */
  arch?: string;
  deployedVersion?: string;
  /** 本机可用的助手包；缺省表示本机还没有可用的助手包。 */
  artifact?: { version: string; sizeBytes: number; signed: boolean };
  /** 远端部署位置的固定写法。 */
  location: string;
  /** 当前会话累计收发字节数。 */
  bytesIn: number;
  bytesOut: number;
}

/** `POST /hosts/:hostId/helper`：主人的选择，只接受 `allowed` / `declined`；返回最新状态。 */
export interface HarnessRemoteHelperConsentRequest {
  consent: Exclude<HarnessRemoteHelperConsent, "unset">;
}

/** `POST /events/:streamId/subscribe`：订阅终端输出；主机与终端列表事件对所有流广播。 */
export interface HarnessRemoteSubscribe {
  terminals: string[];
  sync: boolean;
  /** 订阅中栏会话（`term.transcript` / `term.live`）的终端，与终端画面订阅相互独立，至多 16 个（设计 harnessTermViewDesign §4.3）。 */
  conversation?: string[];
  /** 显式要求服务端对已在订阅集内的终端重新发送 `term.snapshot`（视图挂载或输出缺口重同步时使用）。 */
  resync?: string[];
  /** 前端单调递增的订阅请求序号；服务端丢弃不大于已应用序号的乱序旧请求。 */
  seq?: number;
}

/**
 * `GET /events` 的 NDJSON 事件（每行一个 JSON，空行为心跳）。
 * - `hello`：首个事件，给出 `streamId`；
 * - `term.snapshot`：订阅或背压重同步时先发；`data` 为 base64，写入已 `reset()` 且尺寸为 `cols×rows` 的终端即可还原画面、光标与输入模式；
 * - `term.output`：base64 原始字节，约 16ms 合批；`seq` 为该终端输出字节累计偏移（本事件结束处），用于发现缺口；
 * - `term.state`：终端新建、状态或尺寸变化；`term.removed`：终端已移除；`term.idleClosed`：终端因空闲超时被自动结束；
 * - `term.portHint`：终端输出出现 `localhost:<port>` / `127.0.0.1:<port>` / `0.0.0.0:<port>`（每终端每端口只提示一次），侧边栏提议转发；
 * - `upload.progress`：上传进度；`forward.state` / `forward.removed`：端口转发变化；
 * - `host.state`：主机连接状态变化。
 */
// ---- H2a：远端文件栏（设计 §6.9，均为 `POST /hosts/:hostId/files/<action>`） ----

/** 单次列目录最多返回的条目数。 */
export const harnessRemoteFileListMax = 5000;
/** 拖出到本机的合计上限（字节），超出时改为「下载到…」。 */
export const harnessRemoteStageBytesMax = 50 * 1024 * 1024;

export type HarnessRemoteFileKind = "file" | "dir" | "symlink" | "other";

export interface HarnessRemoteFileEntry {
  name: string;
  kind: HarnessRemoteFileKind;
  size: number;
  /** Unix 秒。 */
  mtime: number;
  /** 权限位（如 `0o755`）。 */
  mode: number;
  /** 符号链接的指向（原样，不解析）。 */
  target?: string;
}

/** `files/list`：`path` 为绝对路径或以 `~` 开头，缺省为主机默认目录，再缺省为家目录。 */
export interface HarnessRemoteFileListRequest {
  path?: string;
  showHidden?: boolean;
}

export interface HarnessRemoteFileList {
  hostId: string;
  path: string;
  parent?: string;
  entries: HarnessRemoteFileEntry[];
  truncated: boolean;
}

export interface HarnessRemoteFilePreviewRequest {
  path: string;
}

export interface HarnessRemoteFilePreview {
  path: string;
  kind: "text" | "image" | "binary" | "tooLarge";
  size: number;
  text?: string;
  dataBase64?: string;
  mime?: string;
  truncated: boolean;
}

/** 单次 `files/stat` 最多查询的路径数（与服务端一致）。 */
export const harnessRemoteFileStatMax = 64;

/** `files/stat`：批量查询路径是否存在及其类型，供远程终端把输出里的文件路径识别为可点开的链接。 */
export interface HarnessRemoteFileStatRequest {
  /** 绝对路径、`~/` 开头或相对家目录的路径。 */
  paths: string[];
}

export interface HarnessRemoteFileStatItem {
  /** 归一后的绝对路径；输入不合法时原样返回。 */
  path: string;
  /** 跟随符号链接后的类型；不存在、无权访问或输入不合法时缺省。 */
  kind?: HarnessRemoteFileKind;
}

export interface HarnessRemoteFileStatResult {
  /** 与请求的 `paths` 逐项对应。 */
  items: HarnessRemoteFileStatItem[];
}

/** `files/upload`：从本机拖到文件栏某个目录（目录递归上传，跳过符号链接）。同名项在 `overwrite` 为假时列入 `skipped`。 */
export interface HarnessRemoteFileUploadRequest {
  dir: string;
  localPaths: string[];
  overwrite?: boolean;
  /** 进度事件 `files.progress` 的操作标识。 */
  opId?: string;
}

/** `files/download`：「下载到…」本机目录。 */
export interface HarnessRemoteFileDownloadRequest {
  paths: string[];
  localDir: string;
  overwrite?: boolean;
  opId?: string;
}

export interface HarnessRemoteFileTransferItem {
  localPath: string;
  remotePath: string;
  size: number;
}

export interface HarnessRemoteFileTransferResult {
  done: HarnessRemoteFileTransferItem[];
  skipped: Array<{ path: string; reason: "exists" | "notFound" | "unsupported" }>;
}

/** `files/stage`：拖出前先下载到本机拖拽缓存；拖拽结束后 `DELETE /stages/:stageId`。 */
export interface HarnessRemoteFileStageRequest {
  paths: string[];
  opId?: string;
}

export interface HarnessRemoteFileStage {
  stageId: string;
  localPaths: string[];
  bytes: number;
}

/** `files/cancel`：取消排队中或进行中的传输；已传完的文件保留，半成品清理，原请求以 `TRANSFER_CANCELLED` 结束。 */
export interface HarnessRemoteFileCancelRequest {
  /** 文件栏操作的 `opId`，或终端上传 `upload.progress` 的 `uploadId`（取消整次上传）。 */
  opId: string;
}

export interface HarnessRemoteFileCancelResult {
  /** 为假表示没有这项传输（已经结束）。 */
  cancelled: boolean;
}

export interface HarnessRemoteFileMkdirRequest {
  path: string;
}

export interface HarnessRemoteFileDeleteRequest {
  paths: string[];
}

export interface HarnessRemoteFileDeleteResult {
  deleted: string[];
}

// ---- H3 远端 git 审阅（只读） ----

export interface HarnessRemoteGitStatusRequest {
  /** 仓库内任意目录；状态始终相对仓库根。 */
  path: string;
}

export interface HarnessRemoteGitDiffRequest {
  path: string;
  /** 相对仓库根的文件路径。 */
  file: string;
  /** 重命名条目的旧路径。 */
  origPath?: string;
  staged?: boolean;
  untracked?: boolean;
}

/** 某一侧的增删行数；二进制文件为 null。 */
export interface HarnessRemoteGitCounts {
  added: number | null;
  removed: number | null;
}

export interface HarnessRemoteGitEntry {
  path: string;
  origPath: string | null;
  /** 暂存区状态字母，无改动为空串。 */
  index: string;
  /** 工作树状态字母，无改动为空串。 */
  worktree: string;
  untracked: boolean;
  conflicted: boolean;
  /** 该侧无改动（或未跟踪）时为 null。 */
  staged: HarnessRemoteGitCounts | null;
  unstaged: HarnessRemoteGitCounts | null;
}

export interface HarnessRemoteGitStatus {
  root: string;
  branch: string | null;
  detached: boolean;
  head: string | null;
  upstream: string | null;
  ahead: number | null;
  behind: number | null;
  entries: HarnessRemoteGitEntry[];
  truncated: boolean;
}

export interface HarnessRemoteGitDiff {
  text: string;
  binary: boolean;
  truncated: boolean;
}

/** 传输状态；`queued` 为同一主机前面还有传输，排队中。 */
export type HarnessRemoteTransferStatus = "queued" | "running" | "done" | "failed" | "cancelled";

export interface HarnessRemoteFileProgress {
  hostId: string;
  opId: string;
  name: string;
  done: number;
  total: number;
  status: HarnessRemoteTransferStatus;
  error?: string;
}

// ---- H2a：工作树镜像同步（设计 §3、§6，`/sync/*`） ----

export type HarnessSyncLanding = "dedicated" | "current";
export type HarnessSyncFilterMode = "gitignore" | "all" | "custom";
export type HarnessSyncSide = "local" | "remote";
export type HarnessSyncDirection = "pull" | "push";

export interface HarnessSyncFilter {
  mode: HarnessSyncFilterMode;
  /** 跟随 `.gitignore` 时仍同步 `.env*`。 */
  syncEnv?: boolean;
  /** 同步 `.memory/`（默认隔离）。 */
  syncMemory?: boolean;
  /** 自定义模式的规则（`.gitignore` 语法）。 */
  rules?: string[];
  forceInclude?: string[];
  exclude?: string[];
}

/** 熔断阈值；`enabled: false` 关闭熔断（分支切换暂停不受影响）。 */
export interface HarnessSyncLimits {
  enabled: boolean;
  addFiles: number;
  addBytes: number;
  deleteFiles: number;
  deleteRatio: number;
}

export interface HarnessSyncBuildPreset {
  /** 新建时可留空，由宿主生成。 */
  presetId: string;
  name: string;
  command: string;
}

export interface HarnessSyncBinding {
  bindingId: string;
  hostId: string;
  remotePath: string;
  localDirectory: string;
  landing: HarnessSyncLanding;
  filter: HarnessSyncFilter;
  limits: HarnessSyncLimits;
  buildPresets: HarnessSyncBuildPreset[];
  /** Unix 毫秒。 */
  createdAt: number;
  /** 远端仓库的主工作树：第一次切换工作树时记下（`remotePath` 始终是当前同步的工作树）。 */
  repoRoot?: string;
  /** 工作树工程的来历（设计 §3.4）：经 Harness 新建或打开的工作树工程才有，归档只对它们开放。 */
  worktreeOf?: HarnessSyncWorktreeOrigin;
}

export interface HarnessSyncWorktreeOrigin {
  /** 本机主工作树（本机不是 git 仓库时为来源工程目录）：工作树工程放在它旁边的 `<目录名>.worktrees/<name>/`。 */
  localMain: string;
  /** 远端主工作树。 */
  remoteMain: string;
  /** 两端一致的目录名，取自分支名。 */
  name: string;
  /** 本机是否为 git 工作树（否则为普通目录，只靠同步落文件）。 */
  localGit: boolean;
}

/**
 * 首次初始化方向：以远端为准 / 以本机为准 / 双向合并（不同的进入冲突列表）/ 按 git 对齐（远端是 git 工作树时的默认：
 * 按两端 git 判断哪一端较新，本机旧版本更新为远端版本，只有本机改动的留在「待推回」，两端都改了的才进入冲突；首次对齐不改动远端）。
 */
export type HarnessSyncInitial = "remote" | "local" | "merge" | "git";

export interface HarnessSyncBindingInput {
  hostId: string;
  remotePath: string;
  localDirectory: string;
  landing: HarnessSyncLanding;
  filter: HarnessSyncFilter;
  limits?: HarnessSyncLimits;
  /** 预检 `needsChoice` 时必填。 */
  initial?: HarnessSyncInitial;
  buildPresets?: HarnessSyncBuildPreset[];
}

export interface HarnessSyncBindingPatch {
  filter?: HarnessSyncFilter;
  limits?: HarnessSyncLimits;
  buildPresets?: HarnessSyncBuildPreset[];
}

/**
 * 同步不会自动进行：`idle` 表示正在检测两端改动（远端改动列在 `incoming`，本机改动列入待推回），
 * `syncing` 只在主人点同步、推回或工具交接时出现。
 */
export type HarnessSyncState = "initializing" | "syncing" | "idle" | "paused" | "offline" | "error";
/** `user`：主人手动停止（重启 Coda、重新连接主机后保持停止）；`burst` / `head`：一次同步改动过多或分支切换，等主人确认。 */
export type HarnessSyncPauseKind = "burst" | "head" | "user" | "lock" | "attention";

/** 一次同步要拉取的新增 / 变更或删除超出阈值，先停下等主人确认。 */
export interface HarnessSyncBurst {
  kind: "add" | "delete";
  files: number;
  bytes: number;
  samples: string[];
  dir?: string;
}

export interface HarnessGitHead {
  commit: string;
  branch?: string;
}

export interface HarnessSyncPause {
  kind: HarnessSyncPauseKind;
  message: string;
  burst?: HarnessSyncBurst;
  head?: { side: HarnessSyncSide; from?: HarnessGitHead; to?: HarnessGitHead };
}

/** 检测到、还没同步到本机的远端改动（同步只由主人或工具手动发起）。 */
export interface HarnessSyncIncoming {
  added: number;
  modified: number;
  deleted: number;
  /** 本机也改过：同步时先三方合并，合并不了进冲突。 */
  both: number;
  /** 新增与变更文件的远端大小合计。 */
  bytes: number;
  /** 样本路径（最多 20 条；远端文件名，不可信）。 */
  samples: string[];
}

/** 一次自动合并记录（两端改动不重叠，已三方合并）。 */
export interface HarnessSyncMergeEntry {
  relPath: string;
  at: number;
  /** 合并结果相对合并前本机版本新增、删除的行数。 */
  added: number;
  removed: number;
}

/** 自动合并统计（自本次运行起）。 */
export interface HarnessSyncMerges {
  count: number;
  /** 最近的记录（最多 20 条，新的在后）。 */
  recent: HarnessSyncMergeEntry[];
}

export interface HarnessSyncStatus {
  binding: HarnessSyncBinding;
  hostAlias: string;
  state: HarnessSyncState;
  pause?: HarnessSyncPause;
  /** `incoming`：还没同步到本机的远端改动数；`pendingPush` 含两端都改了的文件（同步时先合并，合并结果随推回发往远端）。 */
  counts: { tracked: number; pendingPush: number; pendingReview: number; conflicts: number; incoming: number };
  transfer?: { direction: HarnessSyncDirection; files: number; bytes: number; doneBytes: number; rateBps: number; etaMs?: number };
  lastSyncAt?: number;
  localHead?: HarnessGitHead;
  remoteHead?: HarnessGitHead;
  /** 远端有而本机没有的提交数（可经 `historyPull` 回流）。 */
  newRemoteCommits: number;
  error?: string;
  /** 检测到、还没同步到本机的远端改动。 */
  incoming: HarnessSyncIncoming;
  /** 两端同时改动且不重叠时的自动合并记录。 */
  merges: HarnessSyncMerges;
  /** 远端仓库的工作树（随 `HEAD` 检查刷新；非 git 目录时为空）。 */
  worktrees: HarnessSyncWorktree[];
}

/** 远端仓库的一个工作树（`git worktree list` 的一项，裸仓库不列）。 */
export interface HarnessSyncWorktree {
  path: string;
  branch?: string;
  commit?: string;
  /** 主工作树（仓库根目录）。 */
  main: boolean;
  /** 当前同步的就是它。 */
  current: boolean;
  /** 绑定后才出现、尚未切换过去也未忽略的工作树。 */
  isNew: boolean;
  locked: boolean;
  /** 目录已不存在（等待 `git worktree prune`），不能切换。 */
  prunable: boolean;
}

export interface HarnessSyncWorktreeList {
  bindingId: string;
  worktrees: HarnessSyncWorktree[];
}

export interface HarnessSyncWorktreeSwitchRequest {
  /** 目标工作树的远端绝对路径（取自工作树列表）。 */
  path: string;
}

export interface HarnessSyncWorktreeDismissRequest {
  paths: string[];
}

/** 切换后本机 git 的跟随结果：只移动 `HEAD`、分支引用与暂存区，从不改动工作区文件。 */
export interface HarnessSyncGitFollow {
  /** `branch`：本机 `HEAD` 指向同名分支；`detached`：本机同名分支与远端不一致（或远端本身分离），`HEAD` 分离在远端提交上；`skipped`：没有跟随。 */
  outcome: "branch" | "detached" | "skipped";
  branch?: string;
  message: string;
}

export interface HarnessSyncWorktreeSwitchResult {
  status: HarnessSyncStatus;
  /** 从新工作树落到本机（新增或覆盖）的文件数。 */
  pulled: number;
  /** 新工作树里没有、已从本机移入回收目录的文件数。 */
  deleted: number;
  /** 内容与本机一致、按远端摘要核对后无需传输的文件数。 */
  unchanged: number;
  git: HarnessSyncGitFollow;
}

/** 在新工作树中开发（`branch`）或把已有的远端工作树开成工程（`path`），二选一。 */
export interface HarnessSyncWorktreeProjectRequest {
  path?: string;
  /** 远端已有该分支就检出它，没有就新建。 */
  branch?: string;
  /** 新建分支时基于的分支或提交，缺省为当前同步工作树的 HEAD。 */
  base?: string;
}

export interface HarnessSyncWorktreeProjectResult {
  /** 新工程的同步绑定（首轮同步在后台进行）。 */
  status: HarnessSyncStatus;
  localDirectory: string;
  remotePath: string;
  branch?: string;
  createdBranch: boolean;
  createdWorktree: boolean;
  /** 本机检出方式：`branch` 同名分支，`detached` 分离在同一提交，`skipped` 本机不是 git 仓库。 */
  git: HarnessSyncGitFollow;
}

/** `local` 只归档本机（远端工作树保留）；`both` 两端归档（远端未提交改动先存入 git stash）。 */
export type HarnessSyncArchiveScope = "local" | "both";

export interface HarnessSyncArchiveRequest {
  scope: HarnessSyncArchiveScope;
  /** 两端归档且远端有未提交改动（`ARCHIVE_REMOTE_DIRTY`）时，主人确认后置为 `true`。 */
  stashRemote?: boolean;
}

export interface HarnessSyncArchiveResult {
  scope: HarnessSyncArchiveScope;
  localDirectory: string;
  remotePath: string;
  branch?: string;
  /** 并入主工程会话列表的会话数。 */
  sessions: number;
  /** 没同步到远端、移入归档目录保留的本机文件数（构建缓存目录除外）。 */
  keptFiles: number;
  /** 主工程 `.agent/archive/worktrees/` 下的归档目录；没有需要保留的内容时缺省。 */
  archiveDirectory?: string;
  /** 远端未提交改动存入的 git stash 说明。 */
  remoteStash?: string;
  remoteRemoved: boolean;
}

export interface HarnessSyncPreflightRequest {
  hostId: string;
  remotePath: string;
  localDirectory: string;
  landing: HarnessSyncLanding;
  filter?: HarnessSyncFilter;
}

export interface HarnessSyncSidePreflight {
  exists: boolean;
  empty: boolean;
  isGit: boolean;
  head?: HarnessGitHead;
  dirtyFiles: number;
  files: number;
  bytes: number;
  os?: string;
  arch?: string;
}

export type HarnessSyncRelation = "bothEmpty" | "localEmpty" | "remoteEmpty" | "identical" | "sameCommit" | "differentCommit" | "diverged";

/** 某端未提交改动与差异文件的交集（样本最多 8 条）。 */
export interface HarnessSyncDirtyOverlap {
  count: number;
  samples: string[];
}

export interface HarnessSyncPreflight {
  local: HarnessSyncSidePreflight;
  remote: HarnessSyncSidePreflight;
  relation: HarnessSyncRelation;
  differences?: {
    onlyLocal: number;
    onlyRemote: number;
    differing: number;
    samples: string[];
    /** 内容不同的文件里属于本机未提交改动的：选「以远端为准」会覆盖它们（旧版本进回收目录）。 */
    localDirty: HarnessSyncDirtyOverlap;
    /** 内容不同的文件里属于远端未提交改动的：选「以本地为准」会覆盖它们（旧版本进远端回收目录）。 */
    remoteDirty: HarnessSyncDirtyOverlap;
  };
  /** 两端非空且有差异、又不能按 git 对齐：必须三选一。 */
  needsChoice: boolean;
  /** 远端是 git 工作树（本机不是 git 仓库，或与远端同源）：开启时按 git 对齐，这里是预计结果。 */
  gitAlign?: HarnessSyncGitAlign;
  /** 目录已被另一个 Coda App 的同步绑定占用（App 名）。 */
  lockedBy?: string;
  existingBindingId?: string;
  warnings: string[];
  /** 方式 A 的建议目录。 */
  suggestedLocalDirectory?: string;
}

/** 按 git 对齐的预计结果（开启时按当时的两端重新判定）。 */
export interface HarnessSyncGitAlign {
  /** 本机是 git 仓库时的 HEAD。 */
  localHead?: HarnessGitHead;
  remoteHead?: HarnessGitHead;
  /** 对齐后本机 git 跟到远端提交（本机 HEAD 是远端 HEAD 的祖先且不同）。 */
  follow: boolean;
  /** 本机 git 有远端没有的提交（或两端分叉）：本机 git 不跟随，这些提交改过的文件可能列为冲突。 */
  localAhead: boolean;
  same: number;
  /** 从远端更新：本机缺少或是远端历史里的旧版本。 */
  pull: number;
  /** 远端已删除、本机仍是旧版本：删除本机文件（先进回收目录）。 */
  delete: number;
  /** 只有本机改了（或只在本机）：保留本机版本，列入「待推回」。 */
  keep: number;
  /** 两端都改了：先尝试三方自动合并，合并不了进入冲突列表。 */
  conflict: number;
  /** 以上结果中按旧绑定留存的同步记录判断的文件数。 */
  byRecord: number;
  /** 用到的同步记录留存时间（旧绑定删除时，毫秒）。 */
  recordAt?: number;
  /** 各类样本路径（每类最多 6 条）。 */
  samples: { pull: string[]; delete: string[]; keep: string[]; conflict: string[] };
}

export type HarnessSyncChangeKind = "added" | "modified" | "deleted";

export interface HarnessSyncChange {
  relPath: string;
  kind: HarnessSyncChangeKind;
  size?: number;
  at: number;
}

export interface HarnessSyncReviewItem {
  relPath: string;
  /** `exec`：可执行配置；`agent`：Agent 指令文件。 */
  category: "exec" | "agent";
  kind: HarnessSyncChangeKind;
  at: number;
  /** 当前待审版本标记，确认时原样回传以绑定主人查看的内容。 */
  version: string;
  /** 远端是否已提交这份内容（远端工作区与 HEAD 一致且仍是落地时的内容）；查不到时省略。 */
  committed?: boolean;
}

export interface HarnessSyncPending {
  pushes: HarnessSyncChange[];
  reviews: HarnessSyncReviewItem[];
  truncated: boolean;
  /** 远端当前 HEAD（待审项按「已提交 / 未提交」分组时给出）。 */
  remoteHead?: HarnessGitHead;
}

/** 手动同步：`to: "local"` 把远端改动同步到本机并核对一致；`to: "remote"`（默认）同样先同步远端改动、检查冲突，再推回本机待推回的改动。 */
export interface HarnessSyncHandoffRequest {
  to?: HarnessSyncSide;
  timeoutMs?: number;
}

export type HarnessSyncConflictReason = "bothModified" | "modifiedDeleted" | "caseCollision" | "unicodeCollision" | "invalidName";

export interface HarnessSyncConflict {
  relPath: string;
  reason: HarnessSyncConflictReason;
  at: number;
  localSize?: number;
  remoteSize?: number;
}

export interface HarnessSyncHandoffResult {
  pushed: number;
  pulled: number;
  verified: boolean;
  conflicts: HarnessSyncConflict[];
  durationMs: number;
}

export type HarnessSyncPauseAction = "continue" | "exclude" | "undo" | "preferRemote" | "preferLocal" | "stayPaused";

export interface HarnessSyncResolvePauseRequest {
  action: HarnessSyncPauseAction;
  rules?: string[];
}

export interface HarnessSyncResolveConflictRequest {
  relPath: string;
  action: "keepLocal" | "takeRemote" | "resolved";
}

export interface HarnessSyncApproveItem {
  relPath: string;
  version: string;
}

export interface HarnessSyncApproveRequest {
  items: HarnessSyncApproveItem[];
}

export interface HarnessSyncApproveResult {
  status: HarnessSyncStatus;
  approved: string[];
  stale: string[];
}

export interface HarnessSyncConflictOriginsRequest {
  /** 至多 30 个冲突路径。 */
  relPaths: string[];
}

export interface HarnessSyncCommitRef {
  commit: string;
  /** 提交时间（毫秒）。 */
  at: number;
  subject: string;
}

/** 冲突两端的来历：两端修改时间、远端是否已提交与最近的提交、本机版本最接近的远端提交版本。 */
export interface HarnessSyncConflictOrigin {
  relPath: string;
  /** 本机文件修改时间（从远端同步来的文件即当时的落地时间）。 */
  localAt?: number;
  remoteAt?: number;
  /** 远端是 git 仓库时：已提交（已跟踪且与 HEAD 一致）为 true。 */
  remoteCommitted?: boolean;
  /** 远端最近改动该文件的提交。 */
  remoteCommit?: HarnessSyncCommitRef;
  remoteBranch?: string;
  /** 远端该文件最近若干个提交版本里与本机版本最接近的；changedLines 为 0 表示完全相同。 */
  closest?: { commit: HarnessSyncCommitRef; changedLines: number; compared: number };
}

export interface HarnessSyncDiffRequest {
  relPath: string;
  source: "review" | "conflict" | "push";
}

/** 文本对比两侧（各截至 256 KiB）；二进制只给标记。 */
export interface HarnessSyncDiff {
  relPath: string;
  beforeLabel: string;
  afterLabel: string;
  binary: boolean;
  truncated: boolean;
  before?: string;
  after?: string;
}

export interface HarnessSyncTrashBatch {
  batchId: string;
  side: HarnessSyncSide;
  at: number;
  reason: "overwrite" | "delete" | "initial";
  files: number;
  bytes: number;
  samples: string[];
}

export interface HarnessSyncRestoreRequest {
  batchId: string;
}

export interface HarnessSyncRestoreResult {
  restored: number;
}

export interface HarnessSyncHistoryRequest {
  direction: HarnessSyncDirection;
}

export interface HarnessSyncHistoryResult {
  commits: number;
  branch?: string;
  /** 拉取后本机 git 已跟到远端提交（本机落后时）；本机有远端没有的提交时为 false，只取入不跟随。 */
  followed: boolean;
  message: string;
}

export type HarnessRemoteEvent =
  | { type: "hello"; streamId: string }
  | { type: "term.snapshot"; terminalId: string; seq: number; cols: number; rows: number; data: string }
  | { type: "term.output"; terminalId: string; seq: number; data: string }
  | { type: "term.state"; terminal: HarnessRemoteTerminal }
  | { type: "term.removed"; terminalId: string }
  /** 终端空闲超过主机设置的时长，已自动结束（紧跟在 `term.removed` 之后；中栏会话带 `sessionId`）。 */
  | { type: "term.idleClosed"; terminalId: string; hostId: string; title: string; idleMinutes: number; sessionId?: string }
  /** 会话记录增量（只发给订阅了该终端中栏会话的流）：条目来自 `[fromOffset, nextOffset)` 的完整行；`reset` 表示换了会话文件，从新文件开头读起；`meta` 只带这一批里出现过的字段。 */
  | { type: "term.transcript"; terminalId: string; path: string; fromOffset: number; nextOffset: number; entries: HarnessConvEntry[]; meta?: HarnessConvMeta; reset?: boolean }
  /** 实时层：屏幕上会话记录里还没有的进行中内容；`live` 为空表示没有。 */
  | { type: "term.live"; terminalId: string; seq: number; live: HarnessConvLive | null }
  | { type: "term.portHint"; terminalId: string; hostId: string; port: number; text: string }
  | { type: "upload.progress"; terminalId: string; uploadId: string; name: string; sent: number; total: number; status: HarnessRemoteTransferStatus; error?: string }
  | { type: "forward.state"; forward: HarnessRemoteForward }
  | { type: "forward.removed"; forwardId: string; hostId: string }
  | { type: "host.state"; state: HarnessRemoteHostState }
  | { type: "files.progress"; progress: HarnessRemoteFileProgress }
  | { type: "sync.status"; status: HarnessSyncStatus }
  | { type: "sync.removed"; bindingId: string }
  /** 新的工作树工程已建立；`source` 为 `tool` 时来自左侧对话，工程尚未在左侧打开。 */
  | { type: "sync.worktreeProject"; bindingId: string; localDirectory: string; remotePath: string; branch?: string; source: "ui" | "tool" }
  /** 工作树工程已归档（本机工作树已删除）；`source` 为 `tool` 时来自左侧对话，界面据此把它移出左侧工程列表。 */
  | { type: "sync.worktreeArchived"; bindingId: string; localDirectory: string; parentDirectory: string; source: "ui" | "tool" }
  /** 外部来源（ACP 会话、对外 MCP 授权）需要主人授权的卡片；新开的事件流在 `hello` 后补发全部待批。 */
  | { type: "toolkit.approval"; approval: HarnessToolkitApproval }
  /** 卡片已作答或已撤下（调用取消、会话结束）；`choice` 缺省表示未作答即撤下。 */
  | { type: "toolkit.approvalResolved"; approvalId: string; choice?: string }
  /** 远程联调状态变化（开启、停止、命令与卡片计数，设计 harnessRemoteLinkDesign §3）。 */
  | { type: "link.state"; status: HarnessLinkStatus }
  /** 联调审计新增一条。 */
  | { type: "link.audit"; bindingId: string; entry: HarnessLinkAuditEntry }
  /** 远端来信新增或状态变化：联调会话所在的页面在会话空闲时带上 `linkMessageId` 代办投递（§9.2）。 */
  | { type: "link.message"; message: HarnessLinkMessage };

/** 远程联调设置（设计 harnessRemoteLinkDesign §3）：联调会话、持续接管与追加排除。 */
/** 本机命令的授权模式（`L-D13`，设计 §16）：逐条确认、智能允许（规则 + 判断模型）、完全访问。 */
export type HarnessLinkCommandMode = "ask" | "smart" | "full";

export type HarnessLinkSettings = {
  /** 联调会话所在的本机工程目录与会话文件名；未指定时远端 ask / tell 返回「联调会话不可用」。 */
  sessionDirectory?: string;
  sessionFile?: string;
  sessionTitle?: string;
  /** 联调期间主会话可持续接管本绑定所在主机上 Coda 打开的终端（`L-D10`）。 */
  takeover: boolean;
  /** 内置排除清单之外追加的读取排除（`.gitignore` 语法，不能以 `!` 放开内置项）。 */
  excludes: string[];
  /** 本机命令的授权模式，缺省为逐条确认；智能允许须先在设置里选判断模型。 */
  commandMode?: HarnessLinkCommandMode;
  /** 完全访问的时长（分钟，60 或 240）；缺省为到联调结束。 */
  fullAccessMinutes?: number;
};

/** `GET` / `POST /api/harness/remote/link/config`：联调的全局设置（§16.4）。 */
export type HarnessLinkConfig = {
  /** 智能允许的判断模型；为空时不能选智能允许。 */
  reviewModelId: string | null;
};

/** `POST /api/harness/remote/sync/bindings/:bindingId/link`。 */
export type HarnessLinkEnable = { settings: HarnessLinkSettings; riskAccepted: boolean };

export type HarnessLinkRunState = "approval" | "queued" | "running";

/** 远端触发、等批准 / 排队 / 运行中的本机命令。 */
export type HarnessLinkRun = {
  reqId: string;
  command: string;
  /** 相对本机工作区的执行目录（根为空）。 */
  cwd: string;
  terminal: string;
  state: HarnessLinkRunState;
  startedAt: number;
};

/** 一个同步绑定的联调状态；`active` 为 false 时 `reason` 说明停止原因（断线、主人停止、绑定删除）。 */
export type HarnessLinkStatus = {
  bindingId: string;
  hostId: string;
  active: boolean;
  startedAt: number;
  settings: HarnessLinkSettings;
  runs: HarnessLinkRun[];
  pendingCards: number;
  queuedMessages: number;
  /** 无人参与的连续来回到上限（10）而暂停，主人点「继续联调」恢复。 */
  paused: boolean;
  allowedCommands: number;
  /** 有时限的完全访问到期时间（Unix 毫秒）；到期后宿主把 `settings.commandMode` 降级并推送状态。 */
  fullAccessUntil?: number;
  reason?: string;
};

/** 联调审计（只在内存，最近 200 条；停止后保留到下次开启）。 */
export type HarnessLinkAuditEntry = {
  at: number;
  source: string;
  op: string;
  target: string;
  outcome: string;
  bytes: number;
};

export type HarnessLinkMessageState = "queued" | "running" | "done" | "failed";

/** 远端来信（`coda-local ask` / `tell`）。 */
export type HarnessLinkMessage = {
  messageId: string;
  bindingId: string;
  hostId: string;
  sessionDirectory?: string;
  sessionFile?: string;
  source: string;
  terminalId?: string;
  text: string;
  expectsReply: boolean;
  state: HarnessLinkMessageState;
  createdAt: number;
  /** 排队序号（从 1 起，只在排队中时有）。 */
  position?: number;
};

/** `GET /api/harness/remote/hosts/:hostId/selfCheck`：这台主机看起来是否就是本机（`L-D11`），只警告、不阻断。 */
export type HarnessSelfHostCheck = { selfHost: boolean; reasons: string[] };

/** `GET /api/harness/remote/link`：开启中的联调与来信。 */
export type HarnessLinkOverview = { links: HarnessLinkStatus[]; messages: HarnessLinkMessage[] };

/** 外部授权收件箱的一张待批卡片（设计 harnessRemoteToolkitDesign §4）。只能在 Coda 桌面作答，外部客户端自己的确认不算数。 */
export type HarnessToolkitApproval = {
  approvalId: string;
  /** 来源，如「Antigravity 会话 · <目录名>」「外部 Agent · <授权名称>」。 */
  source: string;
  title: string;
  question: string;
  options: string[];
  /** 工具参数（超长时为截断后的文字）。 */
  toolArgs: unknown;
  createdAt: number;
};

/** `POST /api/harness/remote/toolkit/approvals/:approvalId`。 */
export type HarnessToolkitApprovalReply = { choice: string };

/** 远程工具包的工具子集（§5.2）；`vpsListSessions` 始终包含。 */
export type HarnessToolkitSubset = "terminal" | "files" | "ports" | "git" | "sync";

/** 对外 MCP 授权（不含令牌与摘要）。 */
export type HarnessToolkitGrant = {
  grantId: string;
  kind: "acp" | "client";
  name: string;
  subsets: HarnessToolkitSubset[];
  /** 主机范围；缺省为全部主机。 */
  hosts?: string[];
  /** 本机工程目录（上传、附加文件与下载落点的范围）。 */
  localRoot: string;
  createdAt: number;
  lastUsedAt?: number;
};

/** `POST /api/harness/remote/toolkit/grants`。 */
export type HarnessToolkitGrantCreate = {
  name: string;
  subsets: HarnessToolkitSubset[];
  hosts?: string[] | null;
  directory: string;
  /** 主人已勾选剩余风险说明。 */
  acceptRisk: boolean;
};

/** 签发结果：令牌只在这里出现一次。 */
export type HarnessToolkitGrantIssued = {
  grant: HarnessToolkitGrant;
  token: string;
  connection: {
    /** 当前 `/mcp` 地址（端口随 Coda 重启变化）。 */
    url?: string | null;
    /** stdio 桥（经运行信息文件找当前端口，令牌从 `tokenEnv` 环境变量读）。 */
    command?: string | null;
    args: string[];
    tokenEnv: string;
  };
};

/** 路由错误码（`{ code, data, message }` 信封中的 `code` 字段）。 */
export type HarnessRemoteErrorCode =
  | "HOST_NOT_FOUND"
  | "HOST_ALIAS_EXISTS"
  | "HOST_HAS_BINDINGS"
  | "HOST_KEY_CHANGED"
  | "AUTH_FAILED"
  | "AUTH_UNAVAILABLE"
  | "CONNECT_FAILED"
  | "NOT_CONNECTED"
  | "PROMPT_EXPIRED"
  | "SESSION_LIMIT"
  | "TERMINAL_NOT_FOUND"
  | "TERMINAL_ENDED"
  | "STREAM_NOT_FOUND"
  | "VAULT_UNAVAILABLE"
  | "JUMP_HOST_INVALID"
  | "TMUX_UNAVAILABLE"
  | "SESSION_NOT_FOUND"
  | "CC_SESSION_OPEN"
  | "CC_SESSION_ALIVE"
  | "UPLOAD_TOO_LARGE"
  | "UPLOAD_FAILED"
  | "TRANSFER_CANCELLED"
  | "FORWARD_FAILED"
  | "FORWARD_NOT_FOUND"
  | "CONTROL_RECLAIMED"
  | "CONTROL_BUSY"
  | "CONTROL_REQUIRED"
  | "PROMPT_NOT_EMPTY"
  | "AGENT_BUSY"
  | "MESSAGE_NOT_SHOWN"
  | "MESSAGE_MANGLED"
  | "DIALOG_CHANGED"
  | "TRANSCRIPT_UNAVAILABLE"
  | "OWNER_DENIED"
  | "NOT_IMPLEMENTED"
  | "PATH_INVALID"
  | "FILE_EXISTS"
  | "FILE_NOT_FOUND"
  | "STAGE_TOO_LARGE"
  | "STAGE_NOT_FOUND"
  | "NOT_GIT_REPO"
  | "GIT_UNAVAILABLE"
  | "BINDING_NOT_FOUND"
  | "BINDING_EXISTS"
  | "BINDING_LOCKED"
  | "BINDING_LOCK_UNAVAILABLE"
  | "LOCAL_MISSING"
  | "DIRECTORY_NOT_EMPTY"
  | "INITIAL_REQUIRED"
  | "SYNC_PAUSED"
  | "SYNC_BUSY"
  | "SYNC_CONFLICT"
  | "CONFLICT_NOT_FOUND"
  | "TRASH_NOT_FOUND"
  | "HISTORY_UNAVAILABLE"
  | "NOT_A_REPOSITORY"
  | "WORKTREE_NOT_FOUND"
  | "WORKTREE_MISSING"
  | "WORKTREE_BLOCKED"
  | "WORKTREE_BOUND"
  | "WORKTREE_EXISTS"
  | "WORKTREE_PARTIAL"
  | "WORKTREE_LOCKED"
  | "BRANCH_CHECKED_OUT"
  | "LOCAL_NOT_SUPPORTED"
  | "NOT_WORKTREE_PROJECT"
  | "ARCHIVE_BLOCKED"
  | "ARCHIVE_BUSY"
  | "ARCHIVE_REMOTE_DIRTY"
  | "ARCHIVE_TOO_LARGE"
  | "OWNER_UNAVAILABLE"
  | "APPROVAL_NOT_FOUND"
  | "TOO_MANY_APPROVALS";

// ---- 中栏 CC 内核（设计 harnessTermViewDesign，与 crates/codaHarness/src/remote/convApi.rs 逐字段对应） ----

/** 会话记录的展示级条目内容；条目只追加不回改，工具结果是单独的 `toolResult`，按 `toolUseId` 与调用配对。 */
export type HarnessConvBody =
  | { kind: "user"; text: string; images?: number; queued?: boolean }
  | { kind: "command"; name: string; args: string }
  | { kind: "commandOutput"; text: string }
  | { kind: "text"; text: string; messageId?: string; aborted?: boolean; truncated?: boolean }
  | { kind: "thinking"; text: string }
  | { kind: "toolUse"; toolUseId: string; name: string; input: unknown; truncated?: boolean }
  | { kind: "toolResult"; toolUseId: string; text: string; isError?: boolean; truncated?: boolean; extra?: Record<string, unknown> }
  | { kind: "interrupted" }
  | { kind: "turnEnd"; durationMs: number }
  | { kind: "divider"; reason: "compact" | "clear" | string }
  | { kind: "notice"; text: string; level: "info" | "warning" | "error" | string }
  | {
    kind: "taskNotification";
    taskId?: string;
    toolUseId?: string;
    taskKind: "subagent" | "background" | string;
    status?: string;
    summary: string;
    result?: string;
    truncated?: boolean;
    outputFile?: string;
    tokens?: number;
    toolUses?: number;
    durationMs?: number;
  }
  | { kind: "queue"; op: "enqueue" | "remove" | "dequeue" | "popAll" | string; text: string };

/** 一条条目：`id` 为 `<offset>:<index>`，`offset` 为来源行的起始字节偏移。 */
export type HarnessConvEntry = HarnessConvBody & { id: string; offset: number; at?: string };

/** 会话元数据（输入框状态条与标题）；事件里只带出现过的字段，按字段合并。 */
export interface HarnessConvMeta {
  model?: string;
  permissionMode?: string;
  effort?: string;
  title?: string;
  contextTokens?: number;
  cwd?: string;
  gitBranch?: string;
}

/** `GET /terminals/:terminalId/conversation[?before=&after=&limit=]`：会话记录末尾（`before` 之前）分页，或 `after` 之后的增量追平；终端已结束的中栏会话用 `GET /cc/sessions/:sessionId/conversation`（同样的参数与结果）。 */
export interface HarnessConvPage {
  path: string;
  sessionId: string;
  startOffset: number;
  /** 读到的完整行末尾；`term.transcript` 的 `fromOffset` 大于它时说明有缺口，重新拉取。 */
  endOffset: number;
  hasMore: boolean;
  entries: HarnessConvEntry[];
  meta: HarnessConvMeta;
  /** 这一页取自本机缓存（主机未连接或远端记录读不到）时为缓存最近一次同步的时间（Unix 毫秒）；读自远端时缺省。 */
  cachedAt?: number;
}

/** 实时层（屏幕）：转圈行、正在生成的正文、运行中工具与排队中的消息；等待主人时的对话框；终端页脚上的权限模式。 */
export interface HarnessConvLive {
  spinner?: { verb: string; detail?: string };
  text?: string;
  tool?: { title: string; lines: string[] };
  queued?: string[];
  dialog?: HarnessConvLiveDialog;
  /** `default` / `acceptEdits` / `plan` / `auto` / `bypassPermissions`；会话记录只在下次提交时才写，状态条以这里为准。 */
  mode?: string;
  /** 终端页脚上显示的运行中后台任务 / 子代理计数片段（如 `1 shell`、`2 local agents`）。 */
  background?: string[];
  /** 终端页脚上显示的当前模型名称（如 `agy` 页脚的 `Gemini 4 Neon`）。 */
  model?: string;
  /** 终端页脚上显示的当前思考强度（小写，如 `high`）。 */
  effort?: string;
  /** 终端屏幕状态槽里实时列出的运行中子代理 / 后台任务（如 `agy` 输入框下方的 `● Agent(type: role)  Reading file · 18s`）。 */
  tasks?: HarnessConvLiveTask[];
  /** 终端空输入框里由 CLI 生成的幽灵自动补全建议（仅 Claude Code，已去掉 `↵ send` 等尾注与静态占位符）。 */
  suggestion?: string;
}

/** 终端屏幕状态槽里实时显示的一条子代理或后台任务。 */
export interface HarnessConvLiveTask {
  kind: "subagent" | "background" | string;
  status: "running" | "waiting" | "completed" | "failed" | "stopped" | string;
  title: string;
  subagentType?: string;
  activity?: string;
  elapsed?: string;
}

/** 快捷键作答动作（如 `agy` 远程终端权限横幅的 `ctrl+k approve · alt+j manage`）。 */
export interface HarnessConvLiveDialogAction {
  key: string;
  label: string;
}

/** 屏幕上的编号菜单或快捷键权限横幅（权限菜单、提问菜单、模型选择器、子代理权限横幅）。作答时带 `fingerprint`，画面变了后端返回 `DIALOG_CHANGED`。 */
export interface HarnessConvLiveDialog {
  kind: HarnessRemoteDialogKind;
  /** 选项之上的说明（已去掉框线）。 */
  title: string;
  options: string[];
  selected?: number;
  fingerprint: string;
  /** `model`：`/model` 打开的模型选择器，作答用 `modelPick`（只改本会话），绝不回车。 */
  picker?: "model" | string;
  /** 模型选择器里当前高亮模型支持的思考强度档位（空数组表示明确不支持；缺省表示未列出全部档位）。 */
  effortLevels?: HarnessCcEffort[];
  /** 快捷键作答动作（如 `agy` 的 `Ctrl+K` / `Alt+J`）；非空时按对应快捷键按钮作答而非数字键。 */
  actions?: HarnessConvLiveDialogAction[];
}

/** `GET /terminals/:terminalId/conversation/subagent?agentId=`：子代理自己的会话记录（只读末尾）。 */
export interface HarnessConvSubagent {
  agentId: string;
  entries: HarnessConvEntry[];
  truncated: boolean;
  /** 子代理自身记录中汇总的元数据（模型、思考强度、上下文用量等）。 */
  meta?: HarnessConvMeta;
}

/** `POST /terminals/:terminalId/compose`：中栏输入，按真人输入写入终端。 */
export interface HarnessConvCompose {
  /** 远程 Codex 必填，使用操作发起时的中栏索引号。 */
  expectedSessionId?: string;
  message?: string;
  /** 本机附件路径（拖入的文件），由后端上传。 */
  files?: string[];
  /** 已上传到远端的附件路径（先经 `POST /terminals/:terminalId/files` 上传）：图片粘贴路径，其他文件以「附件：路径」逐行写在正文前。 */
  uploaded?: string[];
  command?: string;
  key?: string;
  queue?: boolean;
  clearPrompt?: boolean;
  dialogFingerprint?: string;
  /** 切权限模式：按 `Shift+Tab` 循环并核对页脚。 */
  mode?: string;
  /** 在已打开的模型选择器里选第几项（从 0 起，须带 `dialogFingerprint`）。 */
  modelPick?: number;
  /** 直接切换模型与（或）思考强度：后端自己打开 `/model`、移到目标、调强度、按 `s` 只改本会话。 */
  switchModel?: { model?: string; effort?: HarnessCcEffort };
}

/** Claude Code 的思考强度（`--effort`，选择器里 `←` / `→` 调节）。 */
export type HarnessCcEffort = "low" | "medium" | "high" | "xhigh" | "max";
export const harnessCcEfforts: readonly HarnessCcEffort[] = ["low", "medium", "high", "xhigh", "max"];

/** `compose` 的结果。 */
export interface HarnessConvComposeOutcome {
  tookControl: boolean;
  queued: boolean;
  transcriptOffset?: number;
  agent: HarnessRemoteTerminal["agent"];
  /** 切权限模式后页脚显示的模式。 */
  mode?: string;
  /** `switchModel` 之后选择器里选中的模型名称（如 `Sonnet 5.5`）。 */
  model?: string;
  /** `switchModel` 之后的思考强度；模型不支持调节时缺省。 */
  effort?: string;
  /** `switchModel` 时选择器里的模型选项行（原样，名称与说明以两个以上空格分隔）。 */
  models?: string[];
  /** `switchModel` 时选择器里观测到的所选模型支持的思考强度档位（空数组表示明确不支持）。 */
  effortLevels?: HarnessCcEffort[];
}

/** 中栏远程 TUI 会话支持的适配器（与 `HarnessRemoteAdapter` 中接入中栏的子集一致）。 */
export type HarnessCcAdapter = "claudeCode" | "agy" | "codex";

/** 中栏远程 TUI 会话索引的一项（本机只存元数据）。 */
export interface HarnessCcSession {
  sessionId: string;
  /** 所属 CLI 适配器；缺省按 `claudeCode` 处理（兼容旧索引）。 */
  adapter?: HarnessCcAdapter;
  hostId: string;
  cwd: string;
  tmuxSession?: string;
  terminalId?: string;
  title: string;
  project?: string;
  /** 最近一次新建或续接时选的模型与思考强度。 */
  model?: string;
  effort?: string;
  /** 实际会话 id 与 `sessionId` 不同时的实际 id（续接与读历史用它）：`agy` 新建后首条消息生成的真实 UUID，或旧版本 `/clear` 后记下的最新 id。 */
  lastSessionId?: string;
  /** 是否已确认存在可读对话历史（新建尚未发消息时为 `false`，旧索引缺省）。 */
  hasHistory?: boolean;
  createdAt: number;
  updatedAt: number;
}

export interface HarnessCcSessionList {
  sessions: HarnessCcSession[];
}

/** `POST /cc/sessions`：在远端新建中栏远程 TUI 会话（受管 tmux 终端）；`resume` 续接远端已有会话。 */
export interface HarnessCcCreate {
  hostId: string;
  cwd: string;
  /** 目标 CLI 适配器（缺省 `claudeCode`）。 */
  adapter?: HarnessCcAdapter;
  project?: string;
  cols?: number;
  rows?: number;
  resume?: string;
  /** 启动参数 `--model`（别名或模型全名）。 */
  model?: string;
  /** 启动参数 `--effort`。 */
  effort?: HarnessCcEffort;
}

/** `PATCH /cc/sessions/:sessionId`。 */
export interface HarnessCcPatch {
  title?: string;
  /** 实际会话 id（兼容旧前端；现由后端在定位会话记录时自行维护）。 */
  lastSessionId?: string;
  /** 受管 tmux 会话已不在远端：清掉会话名，之后不再自动接回（会话仍留在历史里）。 */
  ended?: boolean;
  /** 更新该会话是否已有可读对话历史（左栏据此隐藏无历史信息的空会话）。 */
  hasHistory?: boolean;
}

/** `POST /cc/attach`：把已打开的终端认作中栏会话。 */
export interface HarnessCcAttach {
  terminalId: string;
  project?: string;
}

/** `POST /hosts/:hostId/cc/history` 的正文。 */
export interface HarnessCcHistoryRequest {
  cwd: string;
  adapter?: HarnessCcAdapter;
  /** 是否严格按 `cwd` 过滤（左栏按工程聚合时为 `true`，`agy` 只返回匹配该工作区的可读会话；缺省 `false`）。 */
  filterByCwd?: boolean;
  /** 最多返回的主会话条数（缺省 30，左栏首屏默认传 10，展开后按需放大）。 */
  limit?: number;
}

export interface HarnessCcHistoryItem {
  sessionId: string;
  title: string;
  modifiedAt: number;
  size: number;
  cwd?: string;
}

/** `POST /hosts/:hostId/cc/history`（正文 `{ cwd, adapter?, filterByCwd?, limit? }`）：远端最近有可读历史的 Claude Code（按目录）或 Antigravity 主会话。 */
export interface HarnessCcHistory {
  items: HarnessCcHistoryItem[];
  /** 是否仍有更多未返回的可读主会话。 */
  hasMore?: boolean;
}

/** `POST /hosts/:hostId/cc/history/batch`：按工作区批量验证远端可读主会话（单次 SSH 合并扫描多工作区与多内核，按连接状况自适应分批并发）。 */
export interface HarnessCcHistoryBatchRequest {
  /** 远端工作区绝对路径列表（单次最多 32 个）。 */
  workspaces: string[];
  /** 需要扫描的适配器列表（缺省为 `["claudeCode", "agy", "codex"]`）。 */
  adapters?: HarnessCcAdapter[];
  /** 每个工作区、每个适配器最多返回的主会话条数（缺省 10，上限 100）。 */
  limit?: number;
}

export interface HarnessCcHistoryBatchGroup {
  cwd: string;
  adapter: HarnessCcAdapter;
  items: HarnessCcHistoryItem[];
  hasMore?: boolean;
}

export type { HarnessAccountQuota, HarnessQuotaBucket, HarnessQuotaGroup } from "./harnessAcp";

export interface HarnessCcHistoryBatch {
  groups: HarnessCcHistoryBatchGroup[];
  /** 本次远端扫描耗时（毫秒），供前端自适应并发调度参考。 */
  durationMs: number;
}

