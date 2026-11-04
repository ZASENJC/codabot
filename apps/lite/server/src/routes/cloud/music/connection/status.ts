import { Router } from "express";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

export default Router().get("/", async (req, res) => {
  res.json(success(await u.cloud.runtime(req).musicPartner.status(u.cloud.session(req))));
});
