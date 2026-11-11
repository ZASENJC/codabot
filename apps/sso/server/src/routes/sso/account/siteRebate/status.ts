import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const querySchema = z.strictObject({
  linkToken: z.string().trim().min(16, "站点账号确认凭据无效").max(2048, "站点账号确认凭据无效").optional(),
});

export default Router().get("/", validateFields(querySchema.shape, "query"), async (req, res) => {
  const runtime = u.sso.runtime(req);
  const session = u.sso.session(req);
  const { linkToken } = querySchema.parse(req.query ?? {});
  res.json(success(await runtime.siteRebates.readAccountStatus(session, linkToken)));
});
