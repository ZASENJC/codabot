import { Router } from "express";
import { validateFields } from "@coda/server-kit/middleware";
import { z } from "zod";
import { success } from "@coda/server-kit/response";
import { status } from "../../media";

const fields = { requestId: z.uuid(), recover: z.boolean().optional(), modelId: z.string().max(256).optional() };

export default Router().post("/", validateFields(fields), async (req, res) => {
  const { requestId, recover, modelId } = req.body;
  res.json(success(await status(res.locals.session, requestId, recover, modelId)));
});
