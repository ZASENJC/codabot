import u from "@/utils";
import { Router } from "express";
import { success } from "@/lib/responseFormat";
import { deviceSettings } from "@/lib/restrictedSettings";

const router = Router();

export default router.get("/", (req, res) => {
  u.mcpControl.assertAppRequest(req);
  res.set("Cache-Control", "no-store");
  const settings = u.conf.get("settings", {});
  if (u.cleanNodeMenuSettings(settings)) u.conf.set("settings", settings);
  const view = u.mobileLink.isMobileLinkRequest(req) ? deviceSettings(settings) : { ...settings };
  const savedPick = view.botLastModel as { modelId?: unknown } | undefined;
  if (savedPick && u.desktopProviders.isMagpieModelId(savedPick.modelId)) {
    delete view.botLastModel;
  }
  res.json(success(view));
});
