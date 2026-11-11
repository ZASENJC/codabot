import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({
  linkToken: z.string().trim().min(16, "站点账号确认凭据无效").max(2048, "站点账号确认凭据无效"),
  email: z.email().max(254),
  password: z.string().min(1, "请输入密码").max(1024, "密码长度无效"),
  twoFactorCode: z.string().trim().max(64).optional(),
  turnstileToken: z.string().min(1).max(8192).optional(),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const runtime = u.sso.runtime(req);
  const session = u.sso.session(req);
  res.json(success(await runtime.siteRebates.bindExistingCoda(session, schema.parse(req.body))));
});
