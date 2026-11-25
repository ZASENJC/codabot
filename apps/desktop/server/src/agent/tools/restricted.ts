import type { HostToolDefinition } from "@coda/agent-kernel";

// 标记跟随工具对象继承到子 Agent，不能通过委派重新获得本机管理权限。
const restrictedToolKey = Symbol("restrictedTool");
import { retiredBundledTools } from "@/utils/plugins/tools";

// 受限回合不注册这些插件：QQ 连接器、全局素材库（素材上下文已关闭）、插件构建器、FFmpeg（参数白名单不是进程沙箱）
// 与 browser/webFetch（页级拦截覆盖不了 WebSocket、Worker、弹窗首段与 DNS rebinding，直接不提供）。
const restrictedPlugins = new Set(["qqOfficial", "mailbox", "assetOperator", "pluginBuilder", "ffmpeg", "browser", "webFetch"]);

export function isRestrictedToolPlugin(name: string) {
  return restrictedPlugins.has(name) || retiredBundledTools.has(name);
}

export function areToolsRestricted(tools: HostToolDefinition[]): boolean {
  return tools.some(tool => Reflect.get(tool, restrictedToolKey) === true);
}

export function restrictAgentTools<T extends HostToolDefinition>(tools: T[]): T[] {
  return tools.filter(tool => !restrictedPlugins.has(tool.name) && !restrictedPlugins.has((tool as T & { pluginName?: string }).pluginName ?? "")).map(tool => {
    const restricted = {
      ...tool,
      [restrictedToolKey]: true,
      async execute(...args: Parameters<HostToolDefinition["execute"]>) {
        const input = args[1] as { action?: string; scope?: string; name?: string } | undefined;
        if (tool.name === "teamResources" && input?.action === "write") {
          throw Object.assign(new Error("共享连接不能修改全局团队资料"), { status: 403 });
        }
        if (tool.name === "skillOperator" && (input?.action === "create" || input?.action === "update")) {
          throw Object.assign(new Error("共享连接不能新建或修改技能"), { status: 403 });
        }
        return tool.execute(...args);
      },
    } as T;
    return restricted;
  });
}
