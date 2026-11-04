import { Router } from "express";
import { z } from "zod";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ songId: z.string() });

export default Router().post("/", async (req, res) => {
  const input = schema.parse(req.body);
  try {
    const result = await u.netease.prepareNeteaseLyrics({ songId: input.songId }, u.netease.cloudNeteaseConfig(req));
    res.set("Cache-Control", "no-store").json(success(result));
  } catch (cause) { u.netease.neteaseHttpError(cause); }
});
