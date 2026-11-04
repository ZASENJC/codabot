import { Router } from "express";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

export default Router().get("/", async (req, res) => {
  const runtime = u.cloud.runtime(req);
  const session = u.cloud.session(req);
  try { res.json(success(await runtime.musicRuntime.models(session))); }
  catch (cause) {
    const status = (cause as { status?: number })?.status;
    if (status !== 502 && status !== 503) throw cause;
    res.set("x-coda-music-status", "unavailable");
    res.json(success(await runtime.musicRuntime.ordinaryModels(session), "音乐目录暂时不可用"));
  }
});
