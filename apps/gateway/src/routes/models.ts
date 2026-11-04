import { Router } from "express";
import u from "../utils";

export default Router().get("/", async (req, res) => {
  const gateway = u.gateway.runtime(req);
  const claims = await gateway.authenticateRequest(req);
  res.json(await gateway.listModels(claims));
});
