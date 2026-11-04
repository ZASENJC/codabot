import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";
import { listDesktopMediaModels } from "@/utils/desktop/media";

const schema = z.strictObject({ siteId: z.enum(["coda", "siteA", "siteB"]) });

export default Router().get("/", validateFields(schema.shape, "query"), async (req, res) => {
  u.desktopAccount.guard(req);
  const { siteId } = schema.parse(req.query);
  res.set("Cache-Control", "no-store").json(success(await listDesktopMediaModels(siteId)));
});
