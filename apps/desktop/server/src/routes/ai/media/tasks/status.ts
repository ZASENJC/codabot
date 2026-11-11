import { Router } from "express";
import { withBackgroundActivity } from "@/utils/backgroundActivity";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";
import { statusDesktopMedia, statusDesktopMusic } from "@/utils/desktop/media";

export default Router().post("/", validateFields({
  directory: z.string().min(1).max(4096), taskIds: z.array(z.uuid()).min(1).max(100), kind: z.literal("music").optional(),
}), withBackgroundActivity(async (req, res) => {
  const { directory, taskIds } = req.body;
  const cwd = await u.workspace.resolveWorkspace(req, directory);
  const statuses = req.body.kind === "music" ? await statusDesktopMusic(cwd, taskIds) : await statusDesktopMedia(cwd, taskIds);
  res.set("Cache-Control", "no-store").json(success(statuses));
}));
