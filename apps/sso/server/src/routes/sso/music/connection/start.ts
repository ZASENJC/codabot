import { Router } from "express";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

export default Router().post("/", async (req, res) => {
  res.json(success(await u.sso.runtime(req).musicPartner.start(u.sso.session(req))));
});
