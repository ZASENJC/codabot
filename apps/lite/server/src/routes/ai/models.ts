import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

// 站点由登录会话决定；页面传入的 siteId 只用于桌面多租户切换，这里忽略。
export default Router().get("/", async (req, res) => {
  res.set("Cache-Control", "no-store").json(success(await u.cloud.runtime(req).ai.models(u.cloud.session(req))));
});
