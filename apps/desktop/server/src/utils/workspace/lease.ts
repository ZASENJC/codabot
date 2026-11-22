import type { Request } from "express";
import { isCloudRelayRequest, isMobileLinkRequest } from "@/utils/mobileLink";
import { isWorkspaceLeaseAuthorityExpected, requireWorkspaceLeaseAuthority } from "./leaseAuthority";

// 单端占用：同一工程同一时刻只在一个客户端（本机桌面、线上 Web 接力或设备互联）中打开编辑。
// Tauri 桌面通过父子私有控制通道由 Rust coda_core::lease 担任唯一权威；通道故障直接报错，绝不静默降级回本机 Map。
// 仅在确定无 Rust 权威的运行形态（Electrobun、独立 Server、Android）沿用进程内 Map。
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

export async function claimLease(req: Request, directory: string, clientId: string, force: boolean) {
  const label = clientLabel(req);
  if (isWorkspaceLeaseAuthorityExpected()) {
    return await requireWorkspaceLeaseAuthority().claim(directory, clientId, label, force);
  }
  const now = Date.now();
  const current = leases.get(directory);
  const previous = current?.clientId === clientId ? undefined : current;
  if (previous && previous.expiresAt > now && !force) {
    throw conflict(`项目正在“${previous.label}”中打开`, "leaseHeld");
  }
  if (previous) revoked.add(revokedKey(directory, previous.clientId));
  revoked.delete(revokedKey(directory, clientId));
  const lease = { clientId, label, expiresAt: now + leaseMs };
  leases.set(directory, lease);
  return { expiresAt: lease.expiresAt };
}

export async function renewLease(directory: string, clientId: string) {
  if (isWorkspaceLeaseAuthorityExpected()) {
    return await requireWorkspaceLeaseAuthority().renew(directory, clientId);
  }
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
export async function assertLease(directory: string, clientId: string | undefined) {
  if (isWorkspaceLeaseAuthorityExpected()) {
    await requireWorkspaceLeaseAuthority().assert(directory, clientId);
    return;
  }
  const current = leases.get(directory);
  const heldByOther = current && current.clientId !== clientId && current.expiresAt > Date.now();
  if (heldByOther || (clientId && revoked.has(revokedKey(directory, clientId)))) {
    throw conflict("项目已被其他客户端接管，本次写入已拒绝，请重新打开项目", "leaseLost");
  }
}

export async function releaseLease(directory: string, clientId: string) {
  if (isWorkspaceLeaseAuthorityExpected()) {
    await requireWorkspaceLeaseAuthority().release(directory, clientId);
    return;
  }
  if (leases.get(directory)?.clientId === clientId) leases.delete(directory);
}
