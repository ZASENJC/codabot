import { resolve } from "node:path";
import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { error, success } from "@/lib/responseFormat";

const router = Router();

const qqConnectionKeys: Record<string, readonly string[]> = {
  qqOfficial: ["authMode", "appId", "appSecret", "sandbox"],
};

function canHotApplyQqConfig(
  name: string,
  plugin: Awaited<ReturnType<typeof u.plugins.loadTool>>["plugin"],
  prevRaw: Record<string, unknown>,
  nextParsed: Record<string, unknown>,
) {
  const keys = qqConnectionKeys[name];
  if (!keys || !plugin.manage) return false;
  try {
    const prevParsed = u.plugins.validateToolConfig(plugin, prevRaw) as Record<string, unknown>;
    return keys.every(key => prevParsed[key] === nextParsed[key]);
  } catch {
    return false;
  }
}

export default router.put("/", validateFields({ name: u.plugins.toolNameSchema, config: z.record(z.string(), z.json()) }), async (req, res) => {
  if (!u.workspace.isLocalWorkspaceRequest(req)) return res.status(403).json(error("请在桌面端或服务器本机管理工具", null, 403));
  const { name, config } = req.body;
  const release = u.workspaceFile.lockWorkspaceFiles([resolve(u.plugins.toolsDirectory, `${name}.tool.js`)]);
  try {
    const { plugin, metadata } = await u.plugins.loadTool(name);
    const existingConfigs = u.conf.get("toolConfigs", {}) as Record<string, Record<string, unknown>>;
    const prevConfig = existingConfigs[name] ?? {};
    const prevBaseline = u.plugins.getToolConfig(metadata);
    const mergedInput = name === "qqOfficial" && !config.appSecret && typeof prevConfig.appSecret === "string" && prevConfig.appSecret
      ? { ...config, appSecret: prevConfig.appSecret }
      : config;
    const parsed = u.plugins.validateToolConfig(plugin, mergedInput) as Record<string, unknown>;
    if (name === "mailbox") return res.json(success(parsed, "邮箱连接设置已生效"));
    const saveConfig = async (next: Record<string, unknown>) => {
      const validated = u.plugins.validateToolConfig(plugin, next);
      u.conf.set("toolConfigs", { ...u.conf.get("toolConfigs", {}), [name]: validated });
      return validated;
    };
    // QQ 插件只改模型、回复策略、主人账号等运行期配置且连接凭据未变时，热更新运行中管理器，不断开已有扫码或网关连接。
    if (canHotApplyQqConfig(name, plugin, prevBaseline, parsed)) {
      await saveConfig(parsed);
      const dataDirectory = await u.plugins.toolDataDirectory(name);
      await plugin.manage!("applyConfig", {}, { config: parsed, dataDirectory, saveConfig });
      return res.json(success(parsed, "工具配置已保存"));
    }
    await u.plugins.disposeTool(name);
    await saveConfig(parsed);
    if (name === "qqOfficial" && plugin.manage) {
      const dataDirectory = await u.plugins.toolDataDirectory(name);
      void plugin.manage("autoStart", {}, { config: parsed, dataDirectory, saveConfig }).catch(() => {});
    }
    res.json(success(parsed, "工具配置已保存"));
  } finally { release(); }
});
