import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

export default Router().get("/", (req, res) => {
  u.desktopAccount.guard(req);
  res.set("Cache-Control", "no-store").json(success(u.cloudRelay.getCloudRelayStatus()));
});
