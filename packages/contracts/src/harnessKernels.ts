// Harness 本机内核管理（`/api/harness/kernels*`）前后端契约，与 `crates/codaRuntime/src/routes/harnessKernels` 对应。
import type { AcpVendor } from "./harnessAcp";

export const harnessKernelsApi = "/api/harness/kernels";

export type KernelSource =
  | { kind: "official" }
  | { kind: "npm"; prefix: string }
  | { kind: "brew"; cask: boolean }
  | { kind: "managed" }
  | { kind: "unknown" };

/** 安装目标：`official` 官方安装器全新安装，`update` 按原方式更新；`dsh` 另有 `managed`（Coda 新装）与 `existing`（更新用户原有的）。 */
export type KernelInstallTarget = "official" | "update" | "managed" | "existing";

export type KernelJob = {
  action: "install" | "update" | "pluginImport" | "pluginUpdate" | "pluginRemove";
  phase: "running" | "completed" | "failed" | "cancelled";
  step: string;
  received: number;
  total: number | null;
  cancellable: boolean;
  error: string | null;
  code: string | null;
  note: string | null;
  plugin: string | null;
  /** 被拦下、等主人确认的安装脚本所属的包。 */
  blockedBuilds: string[];
  log: string[];
};

export type KernelInfo = {
  kernel: AcpVendor;
  label: string;
  path: string | null;
  configuredPath: string;
  version: string | null;
  available: boolean;
  error: string | null;
  errorCode: string | null;
  source: KernelSource | null;
  latest: string | null;
  updateAvailable: boolean;
  job: KernelJob | null;
  dsh?: {
    supported: string[];
    existing: { path: string; version: string | null; supported: boolean; source: KernelSource } | null;
    /** Coda 已装好的版本，新的在前。 */
    managed: string[];
    /** 正在使用的 Coda 自装版本；使用原有的时为空。 */
    active: string | null;
  } | null;
};

export type KernelPlugin = {
  profile: string;
  name: string;
  version: string | null;
  description: string | null;
  enabled: boolean;
  kind: "usable" | "webOnly" | "dependency" | "unknown";
  registry: boolean;
  origin: string;
  inCoda: boolean;
};

export type KernelPluginRequest = {
  action: "import" | "update" | "remove";
  name: string;
  profile?: string;
  allowBuilds?: string[];
};

/** 切换条上的一个内核；同一内核的本机与远程共用一个图标。 */
export type HarnessKernelFamily = "coda" | "agy" | "claudeCode" | "codex" | "dsh";

/** 本机界面偏好：切换条隐藏哪些内核、打开工程和新建对话时用哪个（空串为沿用当前内核）。 */
export interface HarnessKernelPrefs {
  readonly hidden: readonly HarnessKernelFamily[];
  readonly default: HarnessKernelFamily | "";
}
