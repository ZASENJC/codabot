import { Router } from "express";
import { z } from "zod";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ directory: z.string().min(1).max(4096), q: z.string() });

export default Router().get("/", async (req, res) => {
  const input = schema.parse(req.query);
  try {
    const config = await u.netease.desktopNeteaseConfig(req, input.directory);
    const result = await u.netease.searchNeteaseLyrics({ q: input.q }, config);
    res.set("Cache-Control", "no-store").json(success(result));
  } catch (cause) { u.netease.neteaseHttpError(cause); }
});
