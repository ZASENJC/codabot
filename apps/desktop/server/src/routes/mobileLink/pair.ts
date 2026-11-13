import u from "@/utils";
import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

const router = Router();

const schema = z.strictObject({
  code: z.string().min(1).max(128).optional(),
  clientNonce: z.string().regex(/^[A-Za-z0-9_-]{16,128}$/).optional(),
  clientProof: z.string().regex(/^[A-Za-z0-9_-]{32,128}$/).optional(),
  name: z.string().trim().min(1).max(100),
  deviceId: z.uuid(),
  appVersion: z.string().regex(/^[\w.+-]{1,64}$/).optional(),
});

export default router.post("/", validateFields(schema.shape), async (req, res) => {
  const input = schema.parse(req.body);
  res.set("Cache-Control", "no-store").json(success(await u.mobileLink.pairMobileDevice(req, input)));
});
