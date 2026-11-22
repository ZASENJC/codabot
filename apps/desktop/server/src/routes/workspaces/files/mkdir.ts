import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

const router = Router();

export default router.post("/", validateFields({
  directory: z.string().min(1).max(4096),
  path: z.string().max(4096),
  recursive: z.boolean().optional(),
}), async (req, res) => {
  const recursive = req.body.recursive === true;
  const { directory, path } = await u.workspaceFile.resolveWorkspaceFile(req, req.body.directory, req.body.path, recursive);
  u.workspaceFile.protectWorkspaceRoot(directory, path);
  if (recursive) {
    u.workspaceFile.assertWorkspaceAncestorsIdle(path);
    await u.workspaceLease.assertLease(directory, req.get("x-coda-lease"));
    await u.workspaceFile.mkdirWorkspaceDirectory(directory, req.body.path, true);
    return res.json(success());
  }
  const release = u.workspaceFile.lockWorkspaceFiles([path]);
  try {
    await u.workspaceLease.assertLease(directory, req.get("x-coda-lease"));
    await u.workspaceFile.mkdirWorkspaceDirectory(directory, req.body.path, false);
  } finally {
    release();
  }
  res.json(success());
});
