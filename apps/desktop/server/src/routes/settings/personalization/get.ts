import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import type { PersonalizationDocument } from "@/utils/personalization";

const router = Router();

export default router.get("/", validateFields({ document: z.enum(u.personalization.personalizationDocuments) }, "query"), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  res.set("Cache-Control", "no-store");
  res.json(success(await u.personalization.readDocument(req.query.document as PersonalizationDocument)));
});
