import { Router } from "express";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

export default Router().get("/", (req, res) => {
  res.json(success(u.cloud.runtime(req).relay.list(u.cloud.session(req).userId)));
});
