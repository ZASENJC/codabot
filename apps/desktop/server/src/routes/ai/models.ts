import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({
  siteId: z.enum(["coda", "siteA", "siteB"]).optional(),
  magpieOnly: z.literal("1").optional(),
});

export default Router().get("/", validateFields(schema.shape, "query"), async (req, res) => {
  u.desktopAccount.guard(req);
  const parsed = schema.parse(req.query);
  res.set("Cache-Control", "no-store");
  if (parsed.magpieOnly === "1") {
    const state = u.mobileLink.isMobileLinkRequest(req) || u.mobileLink.isCloudRelayRequest(req)
      ? { connected: false, generation: "relay", defaultModel: null, models: [] }
      : await u.desktopProviders.getMagpieBridgeState();
    res.set("x-coda-magpie-generation", state.generation);
    if (state.defaultModel) res.set("x-coda-magpie-default-model", state.defaultModel);
    return void res.json(success(state));
  }
  const siteId = u.mobileLink.isMobileLinkRequest(req) || u.mobileLink.isCloudRelayRequest(req) ? undefined : parsed.siteId;
  const { models, gatewayUnavailable, magpieDefaultModel, magpieGeneration } = await u.desktopAi.listDesktopAiModelsForRoute(siteId);
  res.set("x-coda-magpie-generation", magpieGeneration);
  if (magpieDefaultModel) {
    res.set("x-coda-magpie-default-model", magpieDefaultModel);
  }
  if (gatewayUnavailable) {
    res.set("x-coda-gateway-models", "unavailable");
  }
  res.json(success(models));
});
