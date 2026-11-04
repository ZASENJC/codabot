import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import u from "@/utils";

const querySchema = z.strictObject({
  tenant_hint: z.enum(["siteA", "siteB"]),
  kind: z.enum(["catalog", "settings"]),
});

const passthroughHeaders = ["retry-after", "x-partner-no-charge"];

export default Router().get("/", validateFields(querySchema.shape, "query"), async (req, res) => {
  const { tenant_hint, kind } = querySchema.parse(req.query);
  const response = await u.sso.runtime(req).musicPartner.publicRequest(tenant_hint, kind);
  const contentType = response.headers.get("content-type") || "application/json; charset=utf-8";
  res.set("Content-Type", contentType);
  for (const header of passthroughHeaders) {
    const value = response.headers.get(header);
    if (value) {
      res.set(header, value);
    }
  }
  res.status(response.status).send(await response.text());
});
