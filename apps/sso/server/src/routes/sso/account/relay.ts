import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

// 接力链路只对已登录用户返回：桌面与 Web 工作台据此选择服务器原生中继或 Worker 中继。
export default Router().get("/", async (req, res) => {
  u.sso.session(req);
  res.set("Cache-Control", "no-store").json(success(await u.sso.runtime(req).relayRoute()));
});
