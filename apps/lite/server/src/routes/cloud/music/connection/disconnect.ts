import { Router } from "express";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

export default Router().post("/", async (req, res) => {
  await u.cloud.runtime(req).musicPartner.disconnect(u.cloud.session(req));
  res.json(success({ scope: "session" }));
});
