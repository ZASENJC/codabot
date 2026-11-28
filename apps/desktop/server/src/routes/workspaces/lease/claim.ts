import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

const schema = z.strictObject({ directory: z.string().min(1).max(4096), clientId: z.uuid(), force: z.boolean().default(false) });

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const input = schema.parse(req.body);
  const directory = await u.workspace.resolveWorkspace(req, input.directory);
  res.json(success(await u.workspaceLease.claimLease(req, directory, input.clientId, input.force)));
});
