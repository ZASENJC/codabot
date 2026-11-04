import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

export default Router().post("/", validateFields({ directory: z.string().min(1).max(4096), siteId: z.enum(["coda", "siteA", "siteB"]).optional(), requestId: z.uuid(), id: z.string().min(1).max(256), page: z.number().int().positive() }), async (req, res) => {
  const directory = await u.workspace.resolveWorkspace(req, req.body.directory);
  res.set("Cache-Control", "no-store").json(success(await u.desktopMusic.musicRequest(directory, "musicBilibiliExtract", { requestId: req.body.requestId, id: req.body.id, page: req.body.page, siteId: req.body.siteId })));
});
