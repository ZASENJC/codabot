import { Router } from "express";
import { z } from "zod";
import { sendFile } from "@coda/server-kit/files";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";

export default Router().get("/", validateFields({ name: z.string().regex(/^ext-[a-z][a-zA-Z0-9]*$/) }, "query"), async (req, res) => {
  res.set("Cache-Control", "no-cache");
  await sendFile(res, await u.plugins.extPath(req.query.name as string));
});
