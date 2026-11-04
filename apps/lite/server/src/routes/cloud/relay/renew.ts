import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ ticket: z.string().min(16).max(4096) });

// Worker 换取或续签浏览器票据：票据里的工作台会话每次都实时核验，会话失效、账号变化或链路已切回服务器时拒绝。
export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  res.json(success(await u.cloud.runtime(req).relay.renew(schema.parse(req.body).ticket)));
});
