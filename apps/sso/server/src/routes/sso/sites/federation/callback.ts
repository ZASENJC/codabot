import { Router } from "express";
import u from "@/utils";

export default Router().get("/", async (req, res) => {
  const target = await u.sso.runtime(req).federation.callback(req, res);
  res.set("Referrer-Policy", "no-referrer").redirect(303, target);
});
