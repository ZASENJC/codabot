import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

const schema = z.strictObject({ autoStart: z.boolean() });

export default Router().post("/", validateFields(schema.shape), (req, res) => {
  u.desktopAccount.guard(req);
  res.json(success(u.cloudRelay.setCloudRelayAutoStart(schema.parse(req.body).autoStart)));
});
