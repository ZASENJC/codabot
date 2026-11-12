import { Router } from "express";
import { validateFields } from "@/lib/middleware";
import { error, success } from "@/lib/responseFormat";
import u from "@/utils";

// 某天（本机日期 YYYY-MM-DD）文本模型用量，按厂商分组；「昨日用量」小票与应用操作 readDailyUsage 共用。
// 账本是整台电脑的全局用量（含主人私有会话与自定义供应商），只给本机主人看：共享设备、接力与受限会话的应用操作一律拒绝。
export default Router().get("/", validateFields({ date: u.usage.usageDateSchema }, "query"), async (req, res) => {
  if (!u.workspace.isLocalWorkspaceRequest(req)) return res.status(403).json(error("请在桌面端或服务器本机查看模型用量", null, 403));
  res.set("Cache-Control", "no-store").json(success(await u.usage.readDailyUsage(String(req.query.date))));
});
