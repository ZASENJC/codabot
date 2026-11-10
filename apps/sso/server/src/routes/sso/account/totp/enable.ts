import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";
import { stepUpSchema } from "@/utils/sso/twoFactorInput";

const schema = z.strictObject({
  setupToken: z.string().min(16).max(2048),
  code: z.string().trim().regex(/^\d{6}$/),
  stepUp: stepUpSchema.optional(),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const runtime = u.sso.runtime(req);
  const session = u.sso.session(req);
  if (session.tenant !== "coda") throw Object.assign(new Error("仅 Coda Bot 账号支持设置 TOTP"), { status: 403 });
  res.json(success(await runtime.codaProvider.enableTotp(session.userId, session.id, schema.parse(req.body))));
});
