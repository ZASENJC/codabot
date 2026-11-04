import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

export default Router().post("/", validateFields({ directory: z.string().min(1).max(4096), siteId: z.enum(["coda", "siteA", "siteB"]).optional(), requestId: z.uuid(), path: z.string().min(1).max(4096) }), async (req, res) => {
  const directory = await u.workspace.resolveWorkspace(req, req.body.directory);
  res.set("Cache-Control", "no-store").json(success(await u.desktopMusic.musicRequest(directory, "musicUploadCreate", { requestId: req.body.requestId, path: req.body.path, siteId: req.body.siteId })));
});
