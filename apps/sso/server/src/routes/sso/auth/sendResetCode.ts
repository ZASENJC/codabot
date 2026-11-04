import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({
  email: z.email().max(254),
  turnstileToken: z.string().min(1).max(8192).optional(),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const runtime = u.sso.runtime(req);
  await runtime.codaProvider.sendResetCode(schema.parse(req.body));
  res.json(success({ sent: true }));
});
