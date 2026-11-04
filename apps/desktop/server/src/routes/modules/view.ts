import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import u from "@/utils";

export default Router().get("/", validateFields({ name: z.string().regex(/^[a-z][a-zA-Z0-9]{0,63}$/) }, "query"), async (req, res) => {
  u.modules.guard(req, true);
  const html = await u.modules.view(req.query.name as string, req.app);
  res.set({ "Cache-Control": "no-store", "Content-Security-Policy": "frame-ancestors 'self'", "Referrer-Policy": "same-origin" }).type("html").send(html);
});
