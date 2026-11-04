import { Router } from "express";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

export default Router().post("/", async (req, res) => {
  await u.sso.runtime(req).musicPartner.disconnect(u.sso.session(req));
  res.json(success({ scope: "session" }));
});
