import axios from "axios";
import { ElMessageBox } from "element-plus";
import { isWeb } from "./host";

// 单端占用：同一项目同一时刻只在一个客户端中编辑（本机桌面、线上 Web 接力或设备互联）。
// 占用由项目所在的桌面服务端记录；本页打开项目时领取，编辑中续约，离开时释放。被其他端接管后续约失败，页面停止编辑。

const headers = { "x-coda-workspace": "1" };
const heartbeatMs = 30_000;
let active: { directory: string; timer: number } | null = null;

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

async function claim(directory: string, force: boolean) {
  await axios.post("/api/workspaces/lease/claim", { directory, clientId: clientId(), force }, { headers });
}

function renew(directory: string) {
  return axios.post("/api/workspaces/lease/heartbeat", { directory, clientId: clientId() }, { headers }).catch(error => {
    if (conflictCode(error) !== "leaseLost" || active?.directory !== directory) return;
    stopLease();
    window.dispatchEvent(new CustomEvent("coda:lease-lost", { detail: { message: conflictMessage(error) } }));
  });
}

function heartbeat(directory: string) {
  return window.setInterval(() => void renew(directory), heartbeatMs);
}

// 写入被服务端以失去占用拒绝时立即确认，不等下一次心跳，避免继续在注定保存不了的页面上编辑。
export function confirmLeaseAfterRejection(error: unknown) {
  if (active && conflictCode(error) === "leaseLost") void renew(active.directory);
}

// 打开项目前领取占用；其他端正在编辑时询问是否接管，取消返回 false。
export async function acquireLease(directory: string, ask = true) {
  // ACT: 线上 Web 的工程在浏览器本地文件夹，没有桌面服务端记录占用，这里不做单端占用；同一文件夹多标签页互斥需要时改用 Web Locks。
  if (isWeb) return true;
  if (active?.directory === directory) return true;
  stopLease();
  try { await claim(directory, false); }
  catch (error) {
    if (conflictCode(error) !== "leaseHeld") throw error;
    if (!ask) throw new Error(`${conflictMessage(error)}，请回到首页重新打开`);
    const takeover = await ElMessageBox.confirm(`${conflictMessage(error)}。接管后对方会停止编辑并回到首页，对方已保存的内容保留。`, "项目正在其他客户端使用", {
      confirmButtonText: "接管", cancelButtonText: "取消", type: "warning",
    }).then(() => true, () => false);
    if (!takeover) return false;
    await claim(directory, true);
  }
  active = { directory, timer: heartbeat(directory) };
  return true;
}

function stopLease() {
  if (!active) return;
  window.clearInterval(active.timer);
  active = null;
}

export async function releaseLease() {
  const current = active;
  stopLease();
  if (current) await axios.post("/api/workspaces/lease/release", { directory: current.directory, clientId: clientId() }, { headers }).catch(() => {});
}
