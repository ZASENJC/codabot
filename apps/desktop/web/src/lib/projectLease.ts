import axios from "axios";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { useWorkspaceStore } from "@/stores/workspace";
import { isWeb } from "./host";

// 单端占用：同一项目同一时刻只在一个客户端中编辑（本机桌面、线上 Web 接力、设备互联或同一浏览器的多个标签页）。
// 占用在桌面端由服务端记录并续约；线上 Web 本地文件夹工程在同源标签页间经 Web Locks 互斥（ACT: 不同浏览器实例无法共享 Web Locks，跨浏览器依赖画布保存版本校验拦截覆盖）。

const headers = { "x-coda-workspace": "1" };
const heartbeatMs = 30_000;
type ActiveLease = {
  directory: string;
  timer?: number;
  lockName?: string;
  token?: string;
  release?: () => void;
  done?: Promise<void>;
};
let active: ActiveLease | null = null;
const leaseChannel = isWeb && typeof BroadcastChannel === "function" ? new BroadcastChannel("coda.projectLease") : null;

leaseChannel?.addEventListener("message", event => {
  const data = event.data as { type?: string; directory?: string; lockName?: string; token?: string } | null;
  if (!data || data.type !== "takeover" || !active || active.token === data.token) return;
  if (active.lockName === data.lockName || active.directory === data.directory) {
    notifyLeaseLost("项目已在其他标签页中打开");
  }
});

// 每个标签页一个客户端标识：刷新后不变，不同标签页视为不同客户端。
export function clientId() {
  const key = "coda.leaseClientId";
  let value = sessionStorage.getItem(key);
  if (!value) {
    value = crypto.randomUUID();
    sessionStorage.setItem(key, value);
  }
  return value;
}

function conflictCode(error: unknown) {
  return axios.isAxiosError<{ data?: { code?: string } }>(error) && error.response?.status === 409 ? error.response.data?.data?.code : undefined;
}

function conflictMessage(error: unknown) {
  return axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message || error.message : error instanceof Error ? error.message : "项目占用失败";
}

function notifyLeaseLost(message: string) {
  stopLease();
  window.dispatchEvent(new CustomEvent("coda:lease-lost", { detail: { message } }));
}

function webLockName(directory: string) {
  const workspaceStore = useWorkspaceStore();
  const projectId = (workspaceStore.project?.directory === directory
    ? workspaceStore.project.projectId ?? workspaceStore.manifest?.projectId
    : undefined) ?? workspaceStore.projectList.find(item => item.directory === directory)?.projectId;
  return `coda.projectLease:${projectId || directory}`;
}

async function requestWebLock(directory: string, lockName: string, steal: boolean) {
  if (!navigator.locks?.request) {
    throw new Error("当前浏览器不支持 Web Locks，无法保障多标签页独占编辑，请使用桌面版 Chrome 或 Edge 打开项目");
  }
  const token = crypto.randomUUID();
  let releaseLock = () => {};
  const hold = new Promise<void>(resolve => { releaseLock = resolve; });
  let settled = false;
  let grantedResolve!: (granted: boolean) => void;
  let grantedReject!: (error: unknown) => void;
  const granted = new Promise<boolean>((resolve, reject) => {
    grantedResolve = value => { settled = true; resolve(value); };
    grantedReject = error => { settled = true; reject(error); };
  });
  const entry: ActiveLease = { directory, lockName, token, release: releaseLock };
  if (steal) leaseChannel?.postMessage({ type: "takeover", directory, lockName, token });
  const done = navigator.locks.request(
    lockName,
    steal ? { steal: true } : { ifAvailable: true },
    async lock => {
      if (!lock) {
        grantedResolve(false);
        return;
      }
      active = entry;
      if (steal) leaseChannel?.postMessage({ type: "takeover", directory, lockName, token });
      grantedResolve(true);
      await hold;
    },
  ).then(() => {
    if (active?.token === token) notifyLeaseLost("项目已在其他标签页中打开");
  }, error => {
    if (!settled) {
      grantedReject(error);
      return;
    }
    if (active?.token === token) notifyLeaseLost("项目已在其他标签页中打开");
  });
  entry.done = done;
  return granted;
}

async function claim(directory: string, force: boolean) {
  await axios.post("/api/workspaces/lease/claim", { directory, clientId: clientId(), force }, { headers });
}

// 只有 409 leaseLost 才结束占用；503 等暂时性错误忽略，下一拍再续。
// 按发请求时的占用对象比对：期间已释放并重新领取（哪怕是同一目录）时，迟到的旧结果不结束新占用。
function renew(lease: ActiveLease) {
  return axios.post("/api/workspaces/lease/heartbeat", { directory: lease.directory, clientId: clientId() }, { headers }).catch(error => {
    if (conflictCode(error) !== "leaseLost" || active !== lease) return;
    notifyLeaseLost(conflictMessage(error));
  });
}

// 写入被服务端以失去占用拒绝时立即确认，不等下一次心跳，避免继续在注定保存不了的页面上编辑。
export function confirmLeaseAfterRejection(error: unknown) {
  if (!isWeb && active && conflictCode(error) === "leaseLost") void renew(active);
}

// NDJSON 流收到 leaseLost 终态错误时立即触发一次续约复核，让工作台立刻响应租约丢失。
export function confirmLeaseLost() {
  if (!isWeb && active) void renew(active);
}

// 打开项目前领取占用；其他端正在编辑时询问是否接管，取消返回 false。
export async function acquireLease(directory: string, ask = true) {
  if (isWeb) {
    const lockName = webLockName(directory);
    if (active?.directory === directory && active.lockName === lockName) return true;
    const previous = stopLease();
    if (previous?.done) await previous.done;
    if (await requestWebLock(directory, lockName, false)) return true;
    if (!ask) throw new Error("项目正在其他标签页中打开，请回到首页重新打开");
    const takeover = await confirmDialog.confirm("项目正在其他标签页中打开。接管后对方会停止编辑并回到首页，对方已保存的内容保留。", "项目正在其他客户端使用", {
      confirmButtonText: "接管", cancelButtonText: "取消", type: "warning",
    }).then(() => true, () => false);
    if (!takeover) return false;
    const current = stopLease();
    if (current?.done) await current.done;
    return requestWebLock(directory, lockName, true);
  }
  if (active?.directory === directory) return true;
  stopLease();
  try { await claim(directory, false); }
  catch (error) {
    if (conflictCode(error) !== "leaseHeld") throw error;
    if (!ask) throw new Error(`${conflictMessage(error)}，请回到首页重新打开`);
    const takeover = await confirmDialog.confirm(`${conflictMessage(error)}。接管后对方会停止编辑并回到首页，对方已保存的内容保留。`, "项目正在其他客户端使用", {
      confirmButtonText: "接管", cancelButtonText: "取消", type: "warning",
    }).then(() => true, () => false);
    if (!takeover) return false;
    await claim(directory, true);
  }
  // 并发领取时，等待期间别的调用可能已装上占用与心跳：先停掉，不留孤儿定时器。
  stopLease();
  const lease: ActiveLease = { directory };
  lease.timer = window.setInterval(() => void renew(lease), heartbeatMs);
  active = lease;
  return true;
}

function stopLease() {
  if (!active) return null;
  const current = active;
  active = null;
  if (current.timer !== undefined) window.clearInterval(current.timer);
  current.release?.();
  return current;
}

export async function releaseLease() {
  const current = stopLease();
  if (!current) return;
  if (isWeb) {
    await current.done;
    return;
  }
  await axios.post("/api/workspaces/lease/release", { directory: current.directory, clientId: clientId() }, { headers }).catch(() => {});
}
