import { Router } from "express";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

export default Router().get("/", async (req, res) => {
  u.modules.guard(req);
  res.set("Cache-Control", "no-store").json(success(await u.modules.list()));
});
