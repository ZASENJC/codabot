import type { HarnessSelfHostCheck } from "@coda/contracts/harnessRemote";
import { useHost } from "../host";

// 本机主机警告（设计 harnessRemoteLinkDesign §10，`L-D11`）：添加、编辑或连接的主机看起来就是本机时提醒一次。
// 只警告、不阻断（回环端口上的容器、虚拟机端口转发都是正常用法）；主人可按主机选择「不再提示」。
const dismissPrefix = "codaHarnessSelfHostDismissed:";
// 同一次运行内每台主机只提醒一次（连接与保存可能接连发生）。
const warned = new Set<string>();

export async function warnIfSelfHost(hostId: string) {
  if (!hostId || warned.has(hostId) || localStorage.getItem(dismissPrefix + hostId) === "1") return;
  const { remote, confirmDialog } = useHost();
  let check: HarnessSelfHostCheck;
  try {
    check = await remote.request<HarnessSelfHostCheck>("GET", `/hosts/${hostId}/selfCheck`);
  } catch {
    return;
  }
  if (!check.selfHost || warned.has(hostId)) return;
  warned.add(hostId);
  const message = `远端隔离对它无效，终端里的程序可以直接访问本机。\n\n判断依据：${check.reasons.join("；")}。\n\n如果这是本机上的容器或虚拟机端口转发，可以照常使用。`;
  const dismissed = await confirmDialog
    .confirm(message, "这台主机看起来就是本机", { type: "warning", confirmButtonText: "不再提示", cancelButtonText: "知道了", closeOnClickModal: false })
    .catch(() => null);
  if (dismissed) localStorage.setItem(dismissPrefix + hostId, "1");
}
