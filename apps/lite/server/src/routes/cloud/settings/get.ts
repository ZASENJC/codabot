import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

export default Router().get("/", (req, res) => {
  res.json(success(u.cloud.runtime(req).settings.get(u.cloud.session(req).userId)));
});
