import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

export default Router().put("/", validateFields({ settings: z.record(z.string(), z.json()) }), (req, res) => {
  const saved = u.cloud.runtime(req).workbenchSettings.save(u.cloud.session(req).userId, req.body.settings);
  const general = saved.general as { nodeMenu?: unknown } | undefined;
  res.json(success({ nodeMenu: general?.nodeMenu ?? null }, "设置已保存"));
});
