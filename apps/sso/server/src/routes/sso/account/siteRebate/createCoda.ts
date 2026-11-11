import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({
  linkToken: z.string().trim().min(16, "站点账号确认凭据无效").max(2048, "站点账号确认凭据无效"),
  username: z.string().trim().min(2, "用户名须为 2–32 位中英文、数字或 _ . -").max(32, "用户名须为 2–32 位中英文、数字或 _ . -"),
  email: z.email().max(254),
  verificationCode: z.string().trim().min(1, "请填写邮箱验证码").max(128, "验证码无效或已过期"),
  password: z.string().min(8, "密码长度须为 8–128 位").max(128, "密码长度须为 8–128 位"),
  turnstileToken: z.string().min(1).max(8192).optional(),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const runtime = u.sso.runtime(req);
  const session = u.sso.session(req);
  res.json(success(await runtime.siteRebates.createAndLinkCoda(session, schema.parse(req.body))));
});
