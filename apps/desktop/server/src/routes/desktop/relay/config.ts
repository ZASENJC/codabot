import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

const schema = z.strictObject({
  autoStart: z.boolean().optional(),
  primaryWorkspace: z.boolean().optional(),
  primaryDirectory: z.string().max(4096).optional(),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  u.desktopAccount.guard(req);
  res.json(success(await u.cloudRelay.updateCloudRelayConfig(schema.parse(req.body))));
});
