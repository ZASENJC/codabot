import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

export default Router().post("/", validateFields({ name: z.string().regex(/^[a-z][a-zA-Z0-9]{0,63}$/), action: z.string().regex(/^[a-z][a-zA-Z0-9]{0,63}$/), input: z.unknown().optional() }), async (req, res) => {
  u.modules.guard(req);
  const { name, action, input } = req.body;
  res.set("Cache-Control", "no-store").json(success(await u.modules.run(name, action, input, req.app)));
});
