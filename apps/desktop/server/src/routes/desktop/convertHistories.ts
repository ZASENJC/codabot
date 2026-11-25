import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  if (u.mobileLink.isMobileLinkRequest(req) || u.mobileLink.isCloudRelayRequest(req) || req.get("x-coda-agent-operation")
    || req.get("x-coda-desktop") !== "1" || !u.workspace.isLocalWorkspaceRequest(req)) throw Object.assign(new Error("请在本机设置中转换会话"), { status: 403 });
  u.mcpControl.assertAppRequest(req);
  schema.parse(req.body);
  schema.parse(req.query);
  res.set("Cache-Control", "no-store").json(success(await u.convertKnownHistories()));
});
