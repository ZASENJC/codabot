import { Router } from "express";
import { withBackgroundActivity } from "@/utils/backgroundActivity";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";
import { recoverDesktopMusic } from "@/utils/desktop/media";

const schema = z.strictObject({ directory: z.string().min(1).max(4096), taskId: z.uuid() });

export default Router().post("/", validateFields(schema.shape), withBackgroundActivity(async (req, res) => {
  const input = schema.parse(req.body);
  const cwd = await u.workspace.resolveWorkspace(req, input.directory);
  const result = await recoverDesktopMusic(cwd, input.taskId);
  res.set("Cache-Control", "no-store").json(success(result));
}));
