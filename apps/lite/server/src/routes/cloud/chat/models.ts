import { Router } from "express";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

export default Router().get("/", async (req, res) => { res.json(success(await u.cloud.runtime(req).chat.models(u.cloud.session(req)))); });
