import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

export default Router().post("/", async (req, res) => {
  const runtime = u.sso.runtime(req);
  const session = u.sso.session(req);
  if (session.tenant !== "coda") throw Object.assign(new Error("仅 Coda Bot 账号支持通行密钥"), { status: 403 });
  res.json(success(await runtime.codaProvider.challengePasskeyStepUp(session.userId)));
});
