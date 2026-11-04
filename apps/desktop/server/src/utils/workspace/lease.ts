import type { Request } from "express";
import { isCloudRelayRequest, isMobileLinkRequest } from "@/utils/mobileLink";

// 单端占用：同一工程同一时刻只在一个客户端（本机桌面、线上 Web 接力或设备互联）中打开编辑。
// 占用记录在本机进程内，客户端定时续约；过期或被接管后，原客户端续约失败并停止编辑。
const leaseMs = 90_000;
const leases = new Map<string, { clientId: string; label: string; expiresAt: number }>();
// 失去占用的客户端在重新领取前不能写入；接管方离开后也不解除，否则旧页面排队的快照还能盖掉接管方保存的内容。
const revoked = new Set<string>();

function revokedKey(directory: string, clientId: string) {
  return `${directory}\0${clientId}`;
}

function clientLabel(req: Request) {
  if (isCloudRelayRequest(req)) return "线上 Web 接力";
  if (isMobileLinkRequest(req)) return "设备互联的其他设备";
  return "本机桌面客户端";
}

function conflict(message: string, code: "leaseHeld" | "leaseLost") {
  return Object.assign(new Error(message), { status: 409, code });
}

export function claimLease(req: Request, directory: string, clientId: string, force: boolean) {
  const now = Date.now();
  const current = leases.get(directory);
  const previous = current?.clientId === clientId ? undefined : current;
  if (previous && previous.expiresAt > now && !force) {
    throw conflict(`项目正在“${previous.label}”中打开`, "leaseHeld");
  }
  if (previous) revoked.add(revokedKey(directory, previous.clientId));
  revoked.delete(revokedKey(directory, clientId));
  const lease = { clientId, label: clientLabel(req), expiresAt: now + leaseMs };
  leases.set(directory, lease);
  return { expiresAt: lease.expiresAt };
}

export function renewLease(directory: string, clientId: string) {
  const current = leases.get(directory);
  if (!current || current.clientId !== clientId) {
    throw conflict(current ? `项目已在“${current.label}”中打开，本端已停止编辑` : "项目占用已失效，请重新打开项目", "leaseLost");
  }
  current.expiresAt = Date.now() + leaseMs;
  return { expiresAt: current.expiresAt };
}

// 调用方须在持有目标文件锁后调用：校验通过的旧写入与接管方的保存互斥，接管方保存的内容不会被它盖掉。
// ACT: 领取占用不等工程内写入结束，Agent 运行期间一直持有会话文件锁，等待会让打开和接管都失败；上限是接管瞬间在途的旧写入仍会落盘。
// 只拒绝他端持有占用或本端已失去占用的写入：没有占用记录的目录（新建工程、打开前补写清单、Coda、服务器工作区选择器）照常写入；
// 过期但没人领取的占用仍归原客户端，电脑休眠唤醒后不被踢出。
export function assertLease(directory: string, clientId: string | undefined) {
  const current = leases.get(directory);
  const heldByOther = current && current.clientId !== clientId && current.expiresAt > Date.now();
  if (heldByOther || (clientId && revoked.has(revokedKey(directory, clientId)))) {
    throw conflict("项目已被其他客户端接管，本次写入已拒绝，请重新打开项目", "leaseLost");
  }
}

export function releaseLease(directory: string, clientId: string) {
  if (leases.get(directory)?.clientId === clientId) leases.delete(directory);
}
