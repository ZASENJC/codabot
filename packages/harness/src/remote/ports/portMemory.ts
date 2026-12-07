import { ref } from "vue";
import { normalizePath } from "../sync/syncFormat";

/**
 * 按工程记住的端口转发（存本机 localStorage，按「工程目录 → 主机」分组）。
 * 工程打开时由用户建立的转发写入；用户主动停止或忘记时删除；断线、Coda 重启只移除后端转发，记忆保留，
 * 主机重新连接（或切回该工程）后由远程会话自动恢复，恢复时从不打开浏览器。
 */
export type RememberedForward = { remoteHost: string; remotePort: number; localPort: number };
type Memory = Record<string, Record<string, RememberedForward[]>>;

const storageKey = "coda.harness.remotePorts";
/** 每个工程、每台主机最多记住的转发条数（超出时丢弃最早的）。 */
const maxPerHost = 20;

const validPort = (value: unknown) => typeof value === "number" && Number.isInteger(value) && value >= 1 && value <= 65535;
const validEntry = (value: unknown): value is RememberedForward => {
  const entry = value as Partial<RememberedForward> | null;
  return Boolean(entry) && typeof entry?.remoteHost === "string" && Boolean(entry.remoteHost) && validPort(entry.remotePort) && validPort(entry.localPort);
};

function load(): Memory {
  try {
    const parsed: unknown = JSON.parse(globalThis.localStorage?.getItem(storageKey) ?? "{}");
    return parsed && typeof parsed === "object" && !Array.isArray(parsed) ? (parsed as Memory) : {};
  } catch {
    return {};
  }
}

// 读一次后放在响应式引用里：端口面板随写入即时刷新。
const memory = ref<Memory>(load());

function save(next: Memory) {
  memory.value = next;
  try {
    globalThis.localStorage?.setItem(storageKey, JSON.stringify(next));
  } catch {
    // 存储不可用（隐私模式、配额满）时只在本次运行内记住。
  }
}

const projectKey = (project: string) => normalizePath(project);
const loopbackHosts = new Set(["127.0.0.1", "::1", "localhost"]);
/** 远端目标是否为回环地址（界面上只显示端口）。 */
export const isLoopback = (host: string) => loopbackHosts.has(host);

export const sameTarget = (left: { remoteHost: string; remotePort: number }, right: { remoteHost: string; remotePort: number }) =>
  left.remotePort === right.remotePort && left.remoteHost === right.remoteHost;

/** 该工程在该主机上记住的转发；未打开工程时为空。 */
export function rememberedForwards(project: string, hostId: string): RememberedForward[] {
  if (!project) return [];
  const list = memory.value[projectKey(project)]?.[hostId];
  return Array.isArray(list) ? list.filter(validEntry) : [];
}

/** 记住（或更新本机端口）；同一目标只留一条。未打开工程时不记。 */
export function rememberForward(project: string, hostId: string, forward: RememberedForward) {
  if (!project) return;
  const key = projectKey(project);
  const hosts = { ...(memory.value[key] ?? {}) };
  const rest = rememberedForwards(project, hostId).filter(item => !sameTarget(item, forward));
  hosts[hostId] = [...rest, { remoteHost: forward.remoteHost, remotePort: forward.remotePort, localPort: forward.localPort }].slice(-maxPerHost);
  save({ ...memory.value, [key]: hosts });
}

/** 忘记该工程在该主机上的某个目标；清空后连同空分组一起删除。 */
export function forgetForward(project: string, hostId: string, target: { remoteHost: string; remotePort: number }) {
  if (!project) return;
  const key = projectKey(project);
  const rest = rememberedForwards(project, hostId).filter(item => !sameTarget(item, target));
  const hosts = { ...(memory.value[key] ?? {}) };
  if (rest.length) hosts[hostId] = rest;
  else delete hosts[hostId];
  const next = { ...memory.value };
  if (Object.keys(hosts).length) next[key] = hosts;
  else delete next[key];
  save(next);
}
