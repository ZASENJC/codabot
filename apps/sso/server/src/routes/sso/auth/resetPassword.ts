import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({
  email: z.email().max(254),
  code: z.string().trim().regex(/^\d{6}$/),
  password: z.string().min(8).max(128),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const runtime = u.sso.runtime(req);
  await runtime.codaProvider.resetPassword(schema.parse(req.body));
  res.json(success({ reset: true }));
});
