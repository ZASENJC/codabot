// Coda Harness 远程 VPS（`/api/harness/remote/*`）前后端共用契约，与 `crates/codaHarness/src/remote/api.rs` 逐字段对应。
// H1a-1 覆盖主机档案、连接认证、普通 PTY 终端与单条多路复用事件流；后续阶段只追加字段与路由（见 docs/harnessRemoteDesign.md）。

export const harnessRemoteApiBase = "/api/harness/remote";

/** 认证方式：本机 ssh-agent / 本机私钥文件 / 导入钥匙串的私钥 / 密码；keyboard-interactive 在连接时按服务器要求弹窗作答。 */
export type HarnessRemoteAuthKind = "agent" | "keyFile" | "vaultKey" | "password";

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
}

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
}

export interface HarnessRemoteHostPatch extends Partial<HarnessRemoteHostInput> {
  /** 删除钥匙串中已保存的凭据。 */
  clearSecret?: boolean;
  /** 移除已确认的指纹（如 VPS 重装），下次连接重新确认。 */
  forgetFingerprint?: boolean;
}

export type HarnessRemoteConnectionStatus = "disconnected" | "connecting" | "connected" | "reconnecting" | "failed";

/** 主机连接状态。 */
export interface HarnessRemoteHostState {
  hostId: string;
  status: HarnessRemoteConnectionStatus;
  /** 失败或重连原因（不含凭据）。 */
  error?: string;
  /** 当前占用的会话通道数与上限（默认按 OpenSSH `MaxSessions 10`，遇拒绝自动收紧）。 */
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
  username: string;
  keyPath?: string;
  proxyJump?: string;
  /** 已有同名别名的主机档案。 */
  exists: boolean;
}

/** `POST /hosts/import`：`{}` 返回预览；`{ aliases }` 导入所选条目并返回新档案。 */
export interface HarnessRemoteImportPreview {
  entries: HarnessRemoteImportEntry[];
  /** 未支持的指令或块（如 `Match`、无法解析的 `Include`），逐条列出供用户知悉。 */
  unsupported: string[];
}

export interface HarnessRemoteImportRequest {
  aliases?: string[];
}

/** `POST /hosts/:hostId/connect` 请求体。 */
export interface HarnessRemoteConnectRequest {
  /** 用户确认过的指纹；与本次服务器公钥一致时写入 knownHosts.json 并继续。 */
  trustFingerprint?: string;
  /** keyboard-interactive 续答。 */
  attemptId?: string;
  answers?: string[];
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
 * 指纹与已确认的不一致时不返回本结果，而是 `409 HOST_KEY_CHANGED` 硬阻断。
 */
export type HarnessRemoteConnectResult =
  | { state: "connected"; host: HarnessRemoteHostState }
  | {
      state: "hostKeyUntrusted";
      keyType: string;
      fingerprint: string;
      /** 与本机 `~/.ssh/known_hosts`（只读参考）的比对结果；记录不一致时同样以 `409 HOST_KEY_CHANGED` 硬阻断。 */
      knownHosts: "match" | "absent";
    }
  | { state: "prompt"; attemptId: string; name: string; instructions: string; prompts: HarnessRemotePrompt[] };

/** 终端启动内容：登录 shell，或在登录 shell 中直接运行远端 CLI（程序退出即终端结束）。 */
export type HarnessRemoteLaunch = "shell" | "claudeCode" | "codex";

/** H1a-1 只有 `plain`；`tmux` 在 H1a-2 加入。 */
export type HarnessRemotePersistence = "plain" | "tmux";

export type HarnessRemoteTerminalStatus = "starting" | "running" | "ended";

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
}

/** `POST /terminals` */
export interface HarnessRemoteOpenTerminal {
  hostId: string;
  launch: HarnessRemoteLaunch;
  persistence?: HarnessRemotePersistence;
  cwd?: string;
  cols: number;
  rows: number;
  title?: string;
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
}

/** `POST /terminals/:terminalId/resize` */
export interface HarnessRemoteResize {
  cols: number;
  rows: number;
}

/** `POST /events/:streamId/subscribe`：订阅终端输出；主机与终端列表事件对所有流广播。 */
export interface HarnessRemoteSubscribe {
  terminals: string[];
  sync: boolean;
}

/**
 * `GET /events` 的 NDJSON 事件（每行一个 JSON，空行为心跳）。
 * - `hello`：首个事件，给出 `streamId`；
 * - `term.snapshot`：订阅或背压重同步时先发；`data` 为 base64，写入已 `reset()` 且尺寸为 `cols×rows` 的终端即可还原画面、光标与输入模式；
 * - `term.output`：base64 原始字节，约 16ms 合批；`seq` 为该终端输出字节累计偏移（本事件结束处），用于发现缺口；
 * - `term.state`：终端新建、状态或尺寸变化；`term.removed`：终端已移除；
 * - `host.state`：主机连接状态变化。
 */
export type HarnessRemoteEvent =
  | { type: "hello"; streamId: string }
  | { type: "term.snapshot"; terminalId: string; seq: number; cols: number; rows: number; data: string }
  | { type: "term.output"; terminalId: string; seq: number; data: string }
  | { type: "term.state"; terminal: HarnessRemoteTerminal }
  | { type: "term.removed"; terminalId: string }
  | { type: "host.state"; state: HarnessRemoteHostState };

/** 路由错误码（`{ code, data, message }` 信封中的 `code` 字段）。 */
export type HarnessRemoteErrorCode =
  | "HOST_NOT_FOUND"
  | "HOST_ALIAS_EXISTS"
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
  | "VAULT_UNAVAILABLE";
