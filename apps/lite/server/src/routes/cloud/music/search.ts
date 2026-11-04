import { Router } from "express";
import { z } from "zod";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ q: z.string() });

export default Router().get("/", async (req, res) => {
  const input = schema.parse(req.query);
  try {
    const result = await u.netease.searchNeteaseLyrics({ q: input.q }, u.netease.cloudNeteaseConfig(req));
    res.set("Cache-Control", "no-store").json(success(result));
  } catch (cause) { u.netease.neteaseHttpError(cause); }
});
