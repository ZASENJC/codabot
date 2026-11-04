import { Router } from "express";
import u from "../../../../utils";

export default Router({ mergeParams: true }).get("/", async (req, res) => {
  await u.gateway.runtime(req).queryAsyncMediaTask(req, res, "video", "/artifacts");
});
