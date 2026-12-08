import type { TenantId } from "@coda/identity/types";

export type AudioTranscriptionConfig = {
  engine: "auto" | "native" | "whisper";
  executablePath: string;
  modelPath: string;
};
export type AudioTranscriptionStatus = {
  supported: boolean;
  engine: "native" | "whisper";
  platform: string;
  label: string;
  reason?: string;
  browserFallback: boolean;
  config: AudioTranscriptionConfig;
  executablePath?: string;
  modelPath?: string;
  canConfigure?: boolean;
};

export type PluginInstallType = "node" | "tool" | "skill" | "agent" | "ext";
export type PluginInstallRequest = { type: PluginInstallType; url: string; fileName: string };
export type AccountLoginRequest = { siteId: TenantId; id: string };
export type DesktopProtocolRequest =
  | ({ action: "install" } & PluginInstallRequest)
  | ({ action: "login" } & AccountLoginRequest);

export type desktopUpdateAttempt = {
  attemptId: string;
  runtimeId: string;
  channel: string;
  targetVersion: string;
  targetHash: string;
  failure?: string;
};

// 签名文件在平台前缀后加 -update.sig.json，使用 Ed25519 签署 payload 的 UTF-8 原文。
export type desktopReleaseSignature = { schemaVersion: 1; payload: string; signature: string };
export const desktopUpdatePrefix = (channel: string, platform: string, arch: string) => `${channel}-${platform}-${arch}-tauri`;
export type desktopReleasePayload = {
  identifier: string;
  channel: string;
  platform: "win" | "macos" | "linux";
  arch: "x64" | "arm64";
  version: string;
  hash: string;
  // 布局 2 起写入签名载荷，使旧版客户端在检查阶段即拦截且与归档内 version.json 一致；布局 1 省略以保持兼容。
  layoutVersion?: 1 | 2;
  // 未压缩 tar 的 SHA-256；完整包解压和补丁链得到的是同一个 tar。
  tarSha256: string;
};

// 模块签名声明 `<kind>-<版本>.sig.json`：与桌面更新同格式、同一把密钥签名；payload 带 kind，
// 桌面更新与各前端模块包的声明不能互相冒用。文件按 `<kind>-<版本>.js` / `.css` 发布在同一更新源目录。
// workbenchHostVersion 是工作台宿主注入接口（packages/workbench/src/host.ts 的 WorkbenchHost）的版本，接口变化时加一。
export const workbenchHostVersion = 7;
export const workbenchFileNames = ["workbench.js", "workbench.css"] as const;
export type workbenchFileName = typeof workbenchFileNames[number];
export const workbenchFileLimits: Record<workbenchFileName, number> = { "workbench.js": 32 * 1024 * 1024, "workbench.css": 8 * 1024 * 1024 };

// harnessHostVersion 是 Coda Harness 宿主注入接口（packages/harness/src/host.ts 的 HarnessHost）的版本，接口变化时加一。
export const harnessHostVersion = 6;
export const harnessFileNames = ["harness.js", "harness.css"] as const;
export type harnessFileName = typeof harnessFileNames[number];
export const harnessFileLimits: Record<harnessFileName, number> = { "harness.js": 32 * 1024 * 1024, "harness.css": 8 * 1024 * 1024 };

// scienceHostVersion 是 Coda for Science 宿主注入接口（packages/science/src/host.ts 的 ScienceHost）的版本，接口变化时加一。
export const scienceHostVersion = 5;
export const scienceFileNames = ["science.js", "science.css"] as const;
export type scienceFileName = typeof scienceFileNames[number];
export const scienceFileLimits: Record<scienceFileName, number> = { "science.js": 32 * 1024 * 1024, "science.css": 8 * 1024 * 1024 };

// newsHostVersion 是 Coda News 宿主注入接口（packages/news/src/host.ts 的 NewsHost）的版本，接口变化时加一。
export const newsHostVersion = 1;
export const newsFileNames = ["news.js", "news.css"] as const;
export type newsFileName = typeof newsFileNames[number];
export const newsFileLimits: Record<newsFileName, number> = { "news.js": 32 * 1024 * 1024, "news.css": 8 * 1024 * 1024 };

export type moduleReleasePayload<Kind extends string = "workbench" | "harness" | "science" | "news", FileName extends string = string> = {
  kind: Kind;
  version: string;
  hostVersion: number;
  files: Record<FileName, { sha256: string; size: number }>;
};
export type workbenchReleasePayload = moduleReleasePayload<"workbench", workbenchFileName>;
export type harnessReleasePayload = moduleReleasePayload<"harness", harnessFileName>;
export type scienceReleasePayload = moduleReleasePayload<"science", scienceFileName>;
export type newsReleasePayload = moduleReleasePayload<"news", newsFileName>;

function parseModuleReleasePayload<Kind extends string, FileName extends string>(
  text: string,
  kind: Kind,
  fileNames: readonly FileName[],
  fileLimits: Record<FileName, number>,
  label: string,
): moduleReleasePayload<Kind, FileName> {
  const value = JSON.parse(text) as Partial<moduleReleasePayload<Kind, FileName>> | null;
  const files = value?.files as Record<string, { sha256?: unknown; size?: unknown }> | undefined;
  const valid = value?.kind === kind && typeof value.version === "string" && /^\d+\.\d+\.\d+(?:-(?:dev|alpha|beta|rc)\.[1-9]\d*)?$/.test(value.version)
    && Number.isSafeInteger(value.hostVersion) && !!files && typeof files === "object"
    && Object.keys(files).length === fileNames.length
    && fileNames.every(name => {
      const file = files[name];
      return typeof file?.sha256 === "string" && /^[a-f0-9]{64}$/.test(file.sha256)
        && Number.isSafeInteger(file.size) && (file.size as number) > 0 && (file.size as number) <= fileLimits[name];
    });
  if (!valid) throw new Error(`${label}签名声明格式无效`);
  return value as moduleReleasePayload<Kind, FileName>;
}

// 严格解析已验签的 payload 原文；格式不符时抛错，不做修正。
export function parseWorkbenchReleasePayload(text: string): workbenchReleasePayload {
  return parseModuleReleasePayload(text, "workbench", workbenchFileNames, workbenchFileLimits, "工作台");
}

export function parseHarnessReleasePayload(text: string): harnessReleasePayload {
  return parseModuleReleasePayload(text, "harness", harnessFileNames, harnessFileLimits, "Harness");
}

export function parseScienceReleasePayload(text: string): scienceReleasePayload {
  return parseModuleReleasePayload(text, "science", scienceFileNames, scienceFileLimits, "Science");
}

export function parseNewsReleasePayload(text: string): newsReleasePayload {
  return parseModuleReleasePayload(text, "news", newsFileNames, newsFileLimits, "News");
}

// 可选远端助手（crates/codaHarness/agent）：Linux 静态 musl 二进制，随版本单独签名发布（kind: "harnessAgent"，与 cli、模块包隔离）。
// 签名载荷覆盖版本、协议号与每个架构的大小和 SHA-256；协议号与助手包 main.rs 的 `protocol` 一致。
export const harnessAgentProtocol = 2;
export const harnessAgentArches = ["linuxX64", "linuxArm64"] as const;
export type harnessAgentArch = typeof harnessAgentArches[number];
export const harnessAgentSizeLimit = 16 * 1024 * 1024;
export type harnessAgentReleasePayload = {
  kind: "harnessAgent";
  version: string;
  protocol: number;
  files: Partial<Record<harnessAgentArch, { sha256: string; size: number }>>;
};

// 严格解析已验签的助手 payload 原文；格式不符时抛错，不做修正。
export function parseHarnessAgentReleasePayload(text: string): harnessAgentReleasePayload {
  const value = JSON.parse(text) as Partial<harnessAgentReleasePayload> | null;
  const files = value?.files as Record<string, { sha256?: unknown; size?: unknown }> | undefined;
  const names = files && typeof files === "object" ? Object.keys(files) : [];
  const valid = value?.kind === "harnessAgent" && typeof value.version === "string" && /^\d+\.\d+\.\d+(?:-(?:dev|alpha|beta|rc)\.[1-9]\d*)?$/.test(value.version)
    && value.protocol === harnessAgentProtocol && names.length > 0
    && names.every(name => {
      const file = files![name];
      return (harnessAgentArches as readonly string[]).includes(name) && typeof file?.sha256 === "string" && /^[a-f0-9]{64}$/.test(file.sha256)
        && Number.isSafeInteger(file.size) && (file.size as number) > 0 && (file.size as number) <= harnessAgentSizeLimit;
    });
  if (!valid) throw new Error("远端助手签名声明格式无效");
  return value as harnessAgentReleasePayload;
}

export type updateSnapshot = {
  version: string;
  channel: string;
  hash: string;
  latestVersion: string;
  latestHash: string;
  error: string;
  updateAvailable: boolean;
  updateReady: boolean;
  updating: boolean;
  canUpdate: boolean;
  manualUpdate?: boolean;
  downloadUrl?: string;
  // `modules`：安装包已就绪，正在预取新版本的模块包（工作台、Harness、Science），重启后不必再下载。
  updateProgress?: { phase: "downloading" | "preparing" | "modules"; received: number; total?: number };
  // 可更新目标的说明（Markdown，已按界面语言取英文或中文段）；发布未附说明或读取失败时省略。
  releaseNotes?: string;
  installFailure?: {
    attemptId: string;
    targetVersion: string;
    targetHash: string;
    currentVersion: string;
    currentHash: string;
    message: string;
    downloadUrl: string;
  };
};

// 本机系统声音的律动：8 段频带强度 0–1（低频在前）、本帧是否落在节拍上、是否判定为正在播放。只有数值，不含音频。
export type MusicPulseFrame = { bands: number[]; beat: boolean; playing: boolean };

export interface DesktopRuntime {
  audioTranscription?: {
    status(lang?: string): Promise<{ supported: boolean; reason?: string }>;
    transcribe(path: string, lang?: string, signal?: AbortSignal): Promise<string>;
  };
  // 有订阅者时抓取系统混音并计算律动，全部退订后停止；当前系统不支持时为 undefined。
  musicPulse?: {
    subscribe(listener: (frame: MusicPulseFrame) => void): () => void;
  };
  openUrl(url: string): void;
  activateWindow?(): void;
  showItemInFolder(path: string): void;
  openPath(path: string): boolean;
  // Tauri 外壳经父子控制通道代读写剪贴板，因此文字读写可能是异步的，调用方一律 await。
  readClipboardText(): string | null | Promise<string | null>;
  readClipboardImage(): Uint8Array | null;
  writeClipboardImage(image: Uint8Array): void;
  writeClipboardText(text: string): void | Promise<void>;
  selectDirectory(): Promise<string | null>;
  allowLocalNavigation?(origin: string): () => void;
  selectSaveFile(fileName: string): Promise<string | null>;
  saveFile(token: string, content: Uint8Array): Promise<boolean>;
  ready(failed?: boolean): Promise<void>;
  openDevTools(): void;
  updater: {
    getLocalInfo(): Promise<{ identifier: string; version: string; channel: string; hash: string; baseUrl: string; updateTrack: "tauri" }>;
    updateInfo(): { version?: string; hash?: string; error?: string; updateAvailable?: boolean; updateReady?: boolean } | undefined;
    checkForUpdate(): Promise<{ error?: string }>;
    onStatusChange?(callback: ((entry: { status: string; details?: { bytesDownloaded?: number; totalBytes?: number } }) => void) | null): void;
    downloadUpdate?(): Promise<void>;
    applyUpdate?(): Promise<void>;
    // 核对已下载的待安装包与签名声明的 tarSha256；不一致时丢弃该包并抛错。
    verifyPrepared?(tarSha256: string): Promise<void>;
    manualUpdate?: boolean;
    downloadUrl?: string;
  };
}

// GET /api/usage/daily?date=YYYY-MM-DD：某天（本机日期）经本机发起的文本模型用量，按厂商分组，厂商与模型按 Token 从多到少排列。
// usd 为按目录单价（美元/1M Token 或美元/次，乘分组倍率）估算的美元金额；没有单价（自定义供应商或站点未定价）的 Token 计入 unpricedTokens，不计入 usd。
export type DailyUsageModel = {
  modelId: string; label: string; vendor: string;
  requests: number; input: number; output: number; cacheRead: number; cacheWrite: number; tokens: number;
  usd: number; unpricedTokens: number;
};
export type DailyUsage = {
  date: string;
  vendors: { vendor: string; tokens: number; usd: number; models: DailyUsageModel[] }[];
  totals: { requests: number; tokens: number; usd: number; unpricedTokens: number };
};

// GET /api/usage/activity[?days=N]：近一年（默认 53 周，起始日为周日）经本机发起的每日文本模型 Token 活跃度汇总。
export type UsageActivityDay = {
  date: string;
  tokens: number;
  requests: number;
  input: number;
  output: number;
  cacheRead: number;
  cacheWrite: number;
  usd: number;
  unpricedTokens: number;
};
export type UsageActivity = {
  startDate: string;
  endDate: string;
  totalTokens: number;
  totalRequests: number;
  activeDays: number;
  days: UsageActivityDay[];
};
