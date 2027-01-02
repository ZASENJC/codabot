import { Router } from "express";
import { success } from "@coda/server-kit/response";
import { begin } from "../../../auth";

export default Router().post("/", async (_req, res) => {
  res.json(success(await begin(res)));
});
