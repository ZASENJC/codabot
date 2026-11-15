import { Router } from "express";
import { parseCustomModelKey } from "@coda/contracts/customModel";
import { success } from "@/lib/responseFormat";
import { validateFields } from "@/lib/middleware";
import u from "@/utils";

const inputSchema = u.bot.botModelConfigSchema.extend({ file: u.bot.botFileSchema });

export default Router().post("/", validateFields(inputSchema.shape), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  if (u.mobileLink.isPairedDeviceRequest(req)) throw Object.assign(new Error("共享设备不能修改主人的模型配置"), { status: 403 });
  const { file, ...config } = inputSchema.parse(req.body);
  if (u.mobileLink.isCloudRelayRequest(req) && parseCustomModelKey(config.modelId)) {
    throw Object.assign(new Error("接力设备只能选择账号模型"), { status: 403 });
  }
  const home = await u.bot.botHome();
  await u.bot.findBot(home, file);
  res.json(success(await u.bot.saveBotSessionModel(home, file, config)));
});
