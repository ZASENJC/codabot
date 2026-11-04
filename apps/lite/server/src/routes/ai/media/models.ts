import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

export default Router().get("/", async (req, res) => {
  const runtime = u.cloud.runtime(req);
  const session = u.cloud.session(req);
  try { res.set("Cache-Control", "no-store").json(success(await runtime.musicRuntime.models(session))); }
  catch (cause) {
    const status = (cause as { status?: number })?.status;
    if (status !== 502 && status !== 503) throw cause;
    res.set({ "Cache-Control": "no-store", "x-coda-music-status": "unavailable" }).json(success(await runtime.musicRuntime.ordinaryModels(session), "音乐目录暂时不可用"));
  }
});
