import u from "@/utils";
import { embeddingModelId } from "@/utils/memoryVector";
import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import { maxSystemPromptLength } from "@/agent/runtime/prompt";
import { t } from "@/lib/i18n";
import { keepDeviceSecrets, protectDeviceSettings } from "@/lib/restrictedSettings";

const router = Router();

export default router.put("/", validateFields({ settings: z.record(z.string(), z.json()).and(z.object({
  agentSystemPrompt: z.string().max(maxSystemPromptLength, { error: () => t`系统提示词不能超过 ${maxSystemPromptLength} 个字符` }).optional(),
  desktopUpdateSource: z.enum(["auto", "official", "github", "custom"]).optional(),
  desktopUpdateCustomUrl: z.string().max(2048).refine(value => !value || u.desktop.isValidUpdateUrl(value),
    "自定义更新源必须是不含账号、查询参数或锚点的 HTTP(S) 地址").optional(),
  mcp: z.object({ enabled: z.boolean().optional(), token: z.string().optional(), port: z.number().int().min(1).max(65535).optional() }).optional(),
  workbench: z.object({ enabled: z.boolean().optional() }).optional(),
  agent: z.object({ kernel: z.enum(["pi", "codacli"]).optional() }).optional(),
})).refine(value => value.desktopUpdateSource !== "custom" || !!value.desktopUpdateCustomUrl, {
  path: ["desktopUpdateCustomUrl"], message: "选择自定义更新源前，请先填写有效地址",
}) }), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const currentStored = u.conf.get("settings", {});
  // 本地配对设备不能改影响主人会话与本机程序的设置；同账号接力可改全部设置，读到的脱敏凭据回存时保留原值。
  const settings = !u.mobileLink.isMobileLinkRequest(req) ? req.body.settings
    : u.mobileLink.isPairedDeviceRequest(req) ? protectDeviceSettings(req.body.settings, currentStored)
      : keepDeviceSecrets(req.body.settings, currentStored);
  u.desktopProviders.sanitizePersistedBotLastModel(settings, currentStored);
  u.removeLegacySettings(settings);
  u.cleanNodeMenuSettings(settings);
  u.conf.set("settings", settings);
  await u.memoryStore.configureMemory(u.personalization.isMemoryEnabled(), embeddingModelId());
  await u.mcpRuntime.reloadMcpRuntime();
  res.json(success({ nodeMenu: u.conf.get("settings.general.nodeMenu") ?? null }, "设置已保存"));
});
