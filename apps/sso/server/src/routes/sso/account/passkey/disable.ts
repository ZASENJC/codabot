import { Router } from "express";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";
import { stepUpSchema } from "@/utils/sso/twoFactorInput";

export default Router().post("/", validateFields(stepUpSchema.shape), async (req, res) => {
  const runtime = u.sso.runtime(req);
  const session = u.sso.session(req);
  if (session.tenant !== "coda") throw Object.assign(new Error("仅 Coda Bot 账号支持设置通行密钥"), { status: 403 });
  await runtime.codaProvider.removeTwoFactor(session.userId, session.id, "passkey", stepUpSchema.parse(req.body));
  res.json(success({ removed: true }));
});
