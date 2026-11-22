import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

const schema = z.strictObject({ directory: z.string().min(1).max(4096), clientId: z.uuid() });

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const input = schema.parse(req.body);
  const directory = await u.workspace.resolveWorkspace(req, input.directory);
  await u.workspaceLease.releaseLease(directory, input.clientId);
  res.json(success({ released: true }));
});
