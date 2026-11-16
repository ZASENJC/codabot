import { Router } from "express";
import { holdConcurrencySlot } from "@coda/server-kit/rateLimit";
import u from "../utils";

export default Router().get("/", async (req, res) => {
  const gateway = u.gateway.runtime(req);
  const claims = await gateway.authenticateRequest(req);
  const format = req.get("anthropic-version") ? "anthropic" : "openai";
  res.json(await holdConcurrencySlot(res, () => gateway.listModels(claims, format)));
});
