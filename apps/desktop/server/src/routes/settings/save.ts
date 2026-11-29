import u from "@/utils";
import { embeddingModelId } from "@/utils/memoryVector";
import { Router } from "express";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import { t } from "@/lib/i18n";
import { settingsSaveShape } from "@coda/contracts/settingsSave";
import { keepDeviceSecrets, protectDeviceSettings } from "@/lib/restrictedSettings";

const router = Router();

// ACT: 桌面（Tauri）上本路由已由原生路由接管，这里只为不传 nativeRoutes 的 Android 保留（见 app.ts）；N1-H/N5-C 删除。
export default router.put("/", validateFields(settingsSaveShape({ systemPromptTooLong: max => t`系统提示词不能超过 ${max} 个字符` })), async (req, res) => {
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
