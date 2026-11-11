import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ siteId: z.enum(["coda", "siteA", "siteB"]).optional() });

export default Router().get("/", validateFields(schema.shape, "query"), async (req, res) => {
  u.desktopAccount.guard(req);
  const siteId = u.mobileLink.isMobileLinkRequest(req) || u.mobileLink.isCloudRelayRequest(req) ? undefined : schema.parse(req.query).siteId;
  const { models, gatewayUnavailable } = await u.desktopAi.listDesktopAiModelsForRoute(siteId);
  res.set("Cache-Control", "no-store");
  if (gatewayUnavailable) {
    res.set("x-coda-gateway-models", "unavailable");
  }
  res.json(success(models));
});
