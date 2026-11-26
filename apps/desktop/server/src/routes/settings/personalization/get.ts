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
  const document = req.query.document as PersonalizationDocument;
  const content = await u.personalization.readDocument(document);
  // 记忆另带记忆库里的有效条目数，删除本地记忆时据此判断是否还有内容。
  res.json(success(document === "memory" ? { ...content, entries: await u.memoryStore.countMemories() } : content));
});
