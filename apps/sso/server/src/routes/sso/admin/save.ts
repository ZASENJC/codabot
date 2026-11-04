import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import { ssoAdminSections } from "@/utils/sso/admin";
import u from "@/utils";

const schema = z.strictObject({ section: z.enum(ssoAdminSections), input: z.record(z.string(), z.unknown()) });

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const { section, input } = schema.parse(req.body);
  res.json(success(await u.sso.runtime(req).admin.save(u.sso.session(req), section, input, req.ip)));
});
