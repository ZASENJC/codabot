import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({
  tenant_hint: z.enum(["siteA", "siteB"]),
  // 登录页自身的查询串，回调后据此继续未完成的授权请求。
  returnQuery: z.string().max(2048).regex(/^(\?[^#]*)?$/),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const { tenant_hint, returnQuery } = schema.parse(req.body);
  res.json(success(await u.sso.runtime(req).federation.start(res, tenant_hint, returnQuery)));
});
