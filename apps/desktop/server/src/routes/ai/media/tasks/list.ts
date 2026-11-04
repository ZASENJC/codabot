import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";
import { listDesktopMediaTasks } from "@/utils/desktop/media";

const schema = z.strictObject({
  directory: z.string().min(1).max(4096),
  limit: z.coerce.number().int().min(1).max(100).default(20),
  offset: z.coerce.number().int().min(0).max(100000).default(0),
});

export default Router().get("/", validateFields(schema.shape, "query"), async (req, res) => {
  const input = schema.parse(req.query);
  const cwd = await u.workspace.resolveWorkspace(req, input.directory);
  res.set("Cache-Control", "no-store").json(success(await listDesktopMediaTasks(cwd, input.limit, input.offset)));
});
