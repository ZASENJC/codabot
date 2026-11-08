import { Router } from "express";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

export default Router().post("/", validateFields(u.audioTranscription.configSchema.shape), (req, res) => {
  if (!u.workspace.isLocalWorkspaceRequest(req)) throw Object.assign(new Error("只能在执行设备本机配置音频转写引擎"), { status: 403 });
  const config = u.audioTranscription.configSchema.parse(req.body);
  // 与普通界面设置分开保存，接力页面的完整设置快照不能覆盖可执行程序配置。
  u.conf.set("audioTranscription", config);
  res.json(success(config));
});
