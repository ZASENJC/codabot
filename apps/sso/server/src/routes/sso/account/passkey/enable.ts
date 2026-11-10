import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";
import { stepUpSchema } from "@/utils/sso/twoFactorInput";

const credentialSchema = z.strictObject({
  id: z.string().min(16).max(1400),
  rawId: z.string().min(16).max(1400).optional(),
  clientDataJSON: z.string().min(16).max(4096),
  attestationObject: z.string().min(32).max(16384),
  transports: z.array(z.string().min(1).max(32)).max(8).optional(),
});

const schema = z.strictObject({
  setupToken: z.string().min(16).max(2048),
  credential: credentialSchema,
  stepUp: stepUpSchema.optional(),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const runtime = u.sso.runtime(req);
  const session = u.sso.session(req);
  if (session.tenant !== "coda") throw Object.assign(new Error("仅 Coda Bot 账号支持设置通行密钥"), { status: 403 });
  res.json(success(await runtime.codaProvider.enablePasskey(session.userId, session.id, schema.parse(req.body))));
});
