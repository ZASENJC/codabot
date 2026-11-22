import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { error, success } from "@/lib/responseFormat";

const router = Router();

export default router.post("/", validateFields({ directory: z.string().min(1).max(4096), path: z.string().min(1).max(4096), target: z.string().min(1).max(4096) }), async (req, res) => {
  const source = await u.workspaceFile.resolveWorkspaceFile(req, req.body.directory, req.body.path);
  const target = await u.workspaceFile.resolveWorkspacePath(source.directory, req.body.target);
  u.workspaceFile.protectWorkspaceRoot(source.directory, source.path);
  u.workspaceFile.protectWorkspaceRoot(target.directory, target.path);
  const failed = await u.workspaceFile.withWorkspaceFileLock([source.path, target.path], async () => {
    try {
      await u.workspaceLease.assertLease(source.directory, req.get("x-coda-lease"));
      await u.workspaceFile.copyWorkspaceFile(source.path, target.path);
      return null;
    } catch (cause) {
      if (!(cause instanceof Error) || (cause as NodeJS.ErrnoException).code !== "ECOPYINCOMPLETE") throw cause;
      return cause.message;
    }
  });
  if (failed !== null) return res.status(500).json(error(failed, { code: "ECOPYINCOMPLETE", partial: true, target: req.body.target }, 500));
  res.json(success());
});
