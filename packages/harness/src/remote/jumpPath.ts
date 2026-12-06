import type { HarnessRemoteHost } from "@coda/contracts/harnessRemote";

/** 跳板链最多 4 跳（与服务端一致）。 */
export const maxJumpHops = 4;

type JumpHost = Pick<HarnessRemoteHost, "hostId" | "alias" | "jumpHostId">;

/** 自某主机上溯的跳板链，按连接顺序（最远的跳板在前）；遇到环或缺失即截止。 */
export function jumpChainOf(hosts: readonly JumpHost[], hostId: string | undefined): JumpHost[] {
  const byId = new Map(hosts.map(item => [item.hostId, item]));
  const chain: JumpHost[] = [];
  const seen = new Set<string>(hostId ? [hostId] : []);
  let next = hostId ? byId.get(hostId)?.jumpHostId : undefined;
  while (next && !seen.has(next) && chain.length < maxJumpHops + 1) {
    const hop = byId.get(next);
    if (!hop) break;
    seen.add(next);
    chain.unshift(hop);
    next = hop.jumpHostId;
  }
  return chain;
}

/** 形如「经 跳板A → 跳板B」；直连返回空串。 */
export function jumpPathText(hosts: readonly JumpHost[], hostId: string | undefined): string {
  const chain = jumpChainOf(hosts, hostId);
  return chain.length ? `经 ${chain.map(item => item.alias).join(" → ")}` : "";
}

/** 依赖 `hostId` 的主机中最深的层数（自己为 0）。 */
function downstreamDepth(hosts: readonly JumpHost[], hostId: string | undefined): number {
  if (!hostId) return 0;
  let depth = 0;
  for (const item of hosts) {
    const chain = jumpChainOf(hosts, item.hostId);
    const at = chain.findIndex(hop => hop.hostId === hostId);
    if (at >= 0) depth = Math.max(depth, chain.length - at);
  }
  return depth;
}

/** 可作为 `hostId`（新建时为空）跳板的主机：排除自己、会成环的和会让任何一条链超出上限的。 */
export function jumpCandidatesOf<T extends JumpHost>(hosts: readonly T[], hostId: string | undefined): T[] {
  const below = downstreamDepth(hosts, hostId);
  return hosts.filter(item => {
    if (item.hostId === hostId) return false;
    const upstream = jumpChainOf(hosts, item.hostId);
    if (hostId && upstream.some(hop => hop.hostId === hostId)) return false;
    return below + 1 + upstream.length <= maxJumpHops;
  });
}
