import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import { ssoAdminSections } from "@/utils/sso/admin";
import u from "@/utils";

const schema = z.object({ section: z.enum(ssoAdminSections) });

export default Router().get("/", validateFields(schema.shape, "query"), async (req, res) => {
  const { section } = schema.parse(req.query);
  const { section: _section, ...query } = req.query;
  res.json(success(await u.sso.runtime(req).admin.read(u.sso.session(req), section, query)));
});
