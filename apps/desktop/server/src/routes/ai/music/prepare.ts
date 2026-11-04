import { Router } from "express";
import { z } from "zod";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ directory: z.string().min(1).max(4096), songId: z.string() });

export default Router().post("/", async (req, res) => {
  const input = schema.parse(req.body);
  try {
    const config = await u.netease.desktopNeteaseConfig(req, input.directory);
    const result = await u.netease.prepareNeteaseLyrics({ songId: input.songId }, config);
    res.set("Cache-Control", "no-store").json(success(result));
  } catch (cause) { u.netease.neteaseHttpError(cause); }
});
