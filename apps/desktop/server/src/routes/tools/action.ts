import { lstat } from "@coda/file";
import { resolve } from "node:path";
import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { getRuntimePlatform } from "@/lib/platform";
import { error, success } from "@/lib/responseFormat";
import { callNativePluginManage, isNativePluginsManaged } from "@/utils/bot/botAuthority";

export default Router().post("/", validateFields({
  name: u.plugins.toolNameSchema,
  action: z.string().trim().min(1).max(100),
  input: z.record(z.string(), z.json()).optional(),
}), async (req, res) => {
  if (!u.workspace.isLocalWorkspaceRequest(req)) return res.status(403).json(error("请在桌面端或服务器本机管理工具", null, 403));
  const { name, action, input } = req.body as { name: string; action: string; input?: Record<string, unknown> };
  if (name === "mailbox") {
    if (!getRuntimePlatform().local || u.mobileLink.isMobileLinkRequest(req)) return res.status(403).json(error("请在本机桌面插件设置中管理邮箱", null, 403));
    const valid = action === "connect" ? z.strictObject({ provider: z.enum(["outlook", "gmail"]) }).safeParse(input)
      : ["status", "cancel", "disconnect"].includes(action) && z.strictObject({}).safeParse(input ?? {});
    if (!valid || !valid.success) return res.status(400).json(error("邮箱管理操作或参数无效", null, 400));
    res.set("Cache-Control", "no-store");
  }
  if (isNativePluginsManaged() && (name === "mailbox" || name === "qqOfficial" || name === "fishPet")) {
    // N2-B2 单一 owner：开关打开时三个后台插件的管理动作全部经私有通道转交 Rust，不在 Bun 建连、轮询或操作悬浮窗。
    const result = await callNativePluginManage(name, action, input ?? {});
    return res.json(success(result));
  }
  await u.workspaceFile.withWorkspaceFileLock([resolve(u.plugins.toolsDirectory, `${name}.tool.js`)], async () => {
    const controller = new AbortController();
    const abort = () => { if (!res.writableEnded) controller.abort(); };
    req.on("aborted", abort);
    res.on("close", abort);
    try {
      const disabled = await lstat(resolve(u.plugins.toolsDirectory, `${name}.disabled`)).catch((err: NodeJS.ErrnoException) => {
        if (err.code === "ENOENT") return null;
        throw err;
      });
      if (disabled) {
        if (name === "fishPet" && action === "status") {
          return res.json(success({ running: false, enabled: false }));
        }
        if (name === "fishPet" && ["open", "openOverlay", "toggle"].includes(action)) {
          await u.plugins.setToolEnabled("fishPet", true);
        } else {
          return res.status(403).json(error("工具已禁用", null, 403));
        }
      }
      const { plugin, metadata } = await u.plugins.loadTool(name);
      if (!plugin.manage) return res.status(400).json(error("工具不支持管理操作", null, 400));
      const config = u.plugins.validateToolConfig(plugin, u.plugins.getToolConfig(metadata));
      const result = await plugin.manage(action, input ?? {}, {
        ...(name === "mailbox" ? { mainMailbox: { file: await u.bot.ensureDefaultBot(await u.bot.botHome()) } } : {}),
        config,
        dataDirectory: await u.plugins.toolDataDirectory(name),
        signal: name === "mailbox" ? AbortSignal.any([controller.signal, u.plugins.getToolLifecycleSignal(name)]) : controller.signal,
        async saveConfig(next) {
          controller.signal.throwIfAborted();
          const parsed = u.plugins.validateToolConfig(plugin, next);
          u.conf.set("toolConfigs", { ...u.conf.get("toolConfigs", {}), [name]: parsed });
          return parsed;
        },
      });
      if (!controller.signal.aborted) res.json(success(result));
    } finally {
      req.off("aborted", abort);
      res.off("close", abort);
    }
  });
});
