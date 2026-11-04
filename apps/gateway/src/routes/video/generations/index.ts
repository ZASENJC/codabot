import { Router } from "express";
import u from "../../../utils";

export default Router().post("/", async (req, res) => {
  await u.gateway.runtime(req).submitAsyncMediaTask(req, res, "video", "/v1/video/generations");
});
