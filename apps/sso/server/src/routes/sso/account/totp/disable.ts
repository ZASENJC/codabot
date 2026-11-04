import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({
  password: z.string().min(1).max(128),
  method: z.enum(["totp", "recovery"]),
  code: z.string().trim().min(1).max(64),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const runtime = u.sso.runtime(req);
  const session = u.sso.session(req);
  if (session.tenant !== "coda") throw Object.assign(new Error("仅 Coda Bot 账号支持设置 TOTP"), { status: 403 });
  await runtime.codaProvider.disableTotp(session.userId, session.id, schema.parse(req.body));
  res.json(success({ disabled: true }));
});
