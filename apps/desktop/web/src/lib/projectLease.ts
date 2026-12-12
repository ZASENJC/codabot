import { clientApi } from "@coda/contracts/clientApi";
import axios from "axios";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { useWorkspaceStore } from "@/stores/workspace";
import { isWeb } from "./host";

// 单端占用：同一项目同一时刻只在一个客户端中编辑（本机桌面、线上 Web 接力、设备互联或同一浏览器的多个标签页）。
// 占用在桌面端由服务端记录并续约；线上 Web 本地文件夹工程在同源标签页间经 Web Locks 互斥（ACT: 不同浏览器实例无法共享 Web Locks，跨浏览器依赖画布保存版本校验拦截覆盖）。
// 本页按持有方分槽（画布工作台 work、Science 论文工作区 science），分屏时两者可同时各持一个目录（docs/moduleSplitDesign.md MS-D9）；
// 服务端按目录记录持有的客户端，两个槽位领取同一目录时共用一份服务端占用，最后一个槽位释放时才真正释放。

const headers = { "x-coda-workspace": "1" };
const heartbeatMs = 30_000;
export type LeaseOwner = "work" | "science";
type ActiveLease = {
  owner: LeaseOwner;
  directory: string;
  timer?: number;
  lockName?: string;
  token?: string;
  release?: () => void;
  done?: Promise<void>;
};
const actives = new Map<LeaseOwner, ActiveLease>();
const leaseChannel = isWeb && typeof BroadcastChannel === "function" ? new BroadcastChannel("coda.projectLease") : null;

leaseChannel?.addEventListener("message", event => {
  const data = event.data as { type?: string; directory?: string; lockName?: string; token?: string } | null;
  if (!data || data.type !== "takeover") return;
  for (const lease of [...actives.values()]) {
    if (lease.token === data.token) continue;
    if (lease.lockName === data.lockName || lease.directory === data.directory) notifyLeaseLost(lease, "项目已在其他标签页中打开");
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

// 失去占用：服务端占用按目录记录，同一目录的槽位一起结束，只派发一次事件；事件带上目录，各页面只处理自己的项目。
function notifyLeaseLost(lease: ActiveLease, message: string) {
  if (actives.get(lease.owner) !== lease) return;
  const owners: LeaseOwner[] = [];
  for (const other of [...actives.values()]) {
    if (other.directory !== lease.directory) continue;
    stopLease(other.owner);
    owners.push(other.owner);
  }
  window.dispatchEvent(new CustomEvent("coda:lease-lost", { detail: { message, directory: lease.directory, owners } }));
}

function sharesServerLease(lease: ActiveLease) {
  return [...actives.values()].some(other => other !== lease && other.directory === lease.directory);
}

function webLockName(directory: string) {
  const workspaceStore = useWorkspaceStore();
  const projectId = (workspaceStore.project?.directory === directory
    ? workspaceStore.project.projectId ?? workspaceStore.manifest?.projectId
    : undefined) ?? workspaceStore.projectList.find(item => item.directory === directory)?.projectId;
  return `coda.projectLease:${projectId || directory}`;
}

async function requestWebLock(owner: LeaseOwner, directory: string, lockName: string, steal: boolean) {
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
  const entry: ActiveLease = { owner, directory, lockName, token, release: releaseLock };
  if (steal) leaseChannel?.postMessage({ type: "takeover", directory, lockName, token });
  const done = navigator.locks.request(
    lockName,
    steal ? { steal: true } : { ifAvailable: true },
    async lock => {
      if (!lock) {
        grantedResolve(false);
        return;
      }
      actives.set(owner, entry);
      if (steal) leaseChannel?.postMessage({ type: "takeover", directory, lockName, token });
      grantedResolve(true);
      await hold;
    },
  ).then(() => {
    notifyLeaseLost(entry, "项目已在其他标签页中打开");
  }, error => {
    if (!settled) {
      grantedReject(error);
      return;
    }
    notifyLeaseLost(entry, "项目已在其他标签页中打开");
  });
  entry.done = done;
  return granted;
}

async function claim(directory: string, force: boolean) {
  await axios.post(clientApi.workspacesLeaseClaim.path, { directory, clientId: clientId(), force }, { headers });
}

// 只有 409 leaseLost 才结束占用；503 等暂时性错误忽略，下一拍再续。
// 按发请求时的占用对象比对：期间已释放并重新领取（哪怕是同一目录）时，迟到的旧结果不结束新占用。
function renew(lease: ActiveLease) {
  return axios.post(clientApi.workspacesLeaseHeartbeat.path, { directory: lease.directory, clientId: clientId() }, { headers }).catch(error => {
    if (conflictCode(error) !== "leaseLost") return;
    notifyLeaseLost(lease, conflictMessage(error));
  });
}

// 写入被服务端以失去占用拒绝时立即确认，不等下一次心跳，避免继续在注定保存不了的页面上编辑。
// 不知道是哪个槽位的写入被拒时复核全部槽位。
export function confirmLeaseAfterRejection(error: unknown) {
  if (!isWeb && conflictCode(error) === "leaseLost") for (const lease of actives.values()) void renew(lease);
}

// NDJSON 流收到 leaseLost 终态错误时立即触发一次续约复核，让工作台立刻响应租约丢失。
export function confirmLeaseLost() {
  if (!isWeb) for (const lease of actives.values()) void renew(lease);
}

// 打开项目前领取占用；其他端正在编辑时询问是否接管，取消返回 false。owner 缺省为画布工作台。
// 线上 Web 没有 Science（scienceInstalled 排除 Web），Web Locks 分支实际只有 work 一个槽位，不处理两个槽位抢同一把锁。
export async function acquireLease(directory: string, ask = true, owner: LeaseOwner = "work") {
  if (isWeb) {
    const lockName = webLockName(directory);
    const current = actives.get(owner);
    if (current?.directory === directory && current.lockName === lockName) return true;
    const previous = stopLease(owner);
    if (previous?.done) await previous.done;
    if (await requestWebLock(owner, directory, lockName, false)) return true;
    if (!ask) throw new Error("项目正在其他标签页中打开，请回到首页重新打开");
    const takeover = await confirmDialog.confirm("项目正在其他标签页中打开。接管后对方会停止编辑并回到首页，对方已保存的内容保留。", "项目正在其他客户端使用", {
      confirmButtonText: "接管", cancelButtonText: "取消", type: "warning",
    }).then(() => true, () => false);
    if (!takeover) return false;
    const stopped = stopLease(owner);
    if (stopped?.done) await stopped.done;
    return requestWebLock(owner, directory, lockName, true);
  }
  if (actives.get(owner)?.directory === directory) return true;
  stopLease(owner);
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
  stopLease(owner);
  const lease: ActiveLease = { owner, directory };
  lease.timer = window.setInterval(() => void renew(lease), heartbeatMs);
  actives.set(owner, lease);
  return true;
}

function stopLease(owner: LeaseOwner) {
  const current = actives.get(owner);
  if (!current) return null;
  actives.delete(owner);
  if (current.timer !== undefined) window.clearInterval(current.timer);
  current.release?.();
  return current;
}

export async function releaseLease(owner: LeaseOwner = "work") {
  const current = actives.get(owner);
  if (!current) return;
  // 另一个槽位还开着同一目录时只停本槽位的续约，服务端占用留给它。
  const shared = sharesServerLease(current);
  stopLease(owner);
  if (isWeb) {
    await current.done;
    return;
  }
  if (shared) return;
  await axios.post(clientApi.workspacesLeaseRelease.path, { directory: current.directory, clientId: clientId() }, { headers }).catch(() => {});
}
