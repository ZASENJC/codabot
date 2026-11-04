import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

export default Router().get("/", async (req, res) => {
  const runtime = u.sso.runtime(req);
  const session = u.sso.session(req);
  res.json(success(await runtime.identity.entitlement(session)));
});
