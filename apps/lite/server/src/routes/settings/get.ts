import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

export default Router().get("/", (req, res) => {
  res.set("Cache-Control", "no-store").json(success(u.cloud.runtime(req).workbenchSettings.get(u.cloud.session(req).userId)));
});
