import { Router } from "express";
import u from "../../utils";

// Anthropic 协议路径 /v1/messages/count_tokens 含下划线，按参数路由承接，其他动作交给 404。
export default Router({ mergeParams: true }).post("/", async (req, res, next) => {
  if ((req.params as { action?: string }).action !== "count_tokens") return next();
  await u.gateway.runtime(req).handleCountTokens(req, res);
});
