import u from "@/utils";
import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

const router = Router();

const schema = z.strictObject({
  code: z.union([z.string().regex(/^\d{12}$/), z.string().min(32).max(128)]),
  name: z.string().trim().min(1).max(100),
});

export default router.post("/", validateFields(schema.shape), (req, res) => {
  const { code, name } = schema.parse(req.body);
  res.set("Cache-Control", "no-store").json(success(u.mobileLink.pairMobileDevice(req, code, name)));
});
