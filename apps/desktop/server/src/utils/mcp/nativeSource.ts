// 桌面缺省由 Rust 宿主提供对外 MCP 独立监听、原生工具注册与外部 MCP 客户端，
// 这里只把监听重载转发给 Rust 宿主并标记外部 MCP 由原生托管；Bun 侧监听与客户端仅保留给 Android。
import { setNativeMcpManaged } from "@/utils/mcp/native";
import { useNativeMcpListener, type NativeMcpStatus } from "@/utils/mcp/runtime";

export { setNativeMcpManaged };

export function attachNativeMcpListenerOnly({ proxyUrl, proxyToken }: { proxyUrl: string; proxyToken: string }) {
  setNativeMcpManaged(true);
  useNativeMcpListener(async () => {
    const reply = await fetch(`${proxyUrl}/_control/mcpServer/reload`, {
      method: "POST", redirect: "error",
      headers: { "x-coda-vault-proxy-token": proxyToken },
    });
    if (!reply.ok) throw new Error("原生 MCP 服务暂时不可用");
    return await reply.json() as NativeMcpStatus;
  });
  return { close() {} };
}
