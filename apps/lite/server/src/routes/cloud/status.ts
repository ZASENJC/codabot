import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

export default Router().get("/", (req, res) => {
  const runtime = u.cloud.runtime(req);
  res.json(success({ mode: "cloud", identityProvider: runtime.identity.id, generationEnabled: runtime.generationEnabled, textEnabled: runtime.chat.enabled }));
});
