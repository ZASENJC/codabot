import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

export default Router().get("/", async (req, res) => {
  const runtime = u.sso.runtime(req);
  u.sso.session(req);
  res.json(success(await runtime.payments.readOptions()));
});
