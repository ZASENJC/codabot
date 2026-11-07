import { Router } from "express";
import { z } from "zod";
import type { DesktopRuntime } from "@coda/contracts/desktop";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

export default Router().get("/", validateFields({ lang: z.string().regex(/^[a-zA-Z]{2,3}(?:-[a-zA-Z0-9]{2,8})*$/).max(40).optional() }, "query"), async (req, res) => {
  u.workspace.assertWorkspaceRequest(req);
  const runtime = req.app.locals.desktop as DesktopRuntime | undefined;
  const status = await u.audioTranscription.getStatus(runtime, req.query.lang as string | undefined);
  res.set("Cache-Control", "no-store").json(success({ ...status, canConfigure: u.workspace.isLocalWorkspaceRequest(req) }));
});
