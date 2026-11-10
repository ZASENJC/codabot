import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

const router = Router();

export default router.post("/", validateFields({ silent: z.enum(["1"]).optional() }, "query"), async (req, res) => {
  await u.desktop.checkDesktopUpdate(req, req.query.silent === "1");
  res.set("Cache-Control", "no-store");
  res.json(success(await u.desktop.getDesktopUpdate(req)));
});
