import { Router } from "express";
import { createHash } from "node:crypto";
import { identityTokenHash } from "@coda/identity/service";
import u from "@/utils";
import { error, success } from "@/lib/responseFormat";

export default Router().post("/", async (req, res) => {
  const runtime = u.cloud.runtime(req);
  if (res.locals.deviceToken) {
    const deviceToken = res.locals.deviceToken as string;
    const relayTokensRevoked = await runtime.logoutDevice(u.cloud.session(req), createHash("sha256").update(deviceToken).digest("hex"));
    return void res.json(success({ upstreamSignedOut: true, relayTokensRevoked }));
  }
  let token: string;
  try { token = runtime.http.readToken(req); }
  catch (cause) { runtime.http.clearSession(res); throw cause; }
  const expected = req.get("x-coda-user");
  const userId = await runtime.identity.sessionUser(token);
  if (!expected || (userId !== undefined && userId !== expected)) {
    res.set("x-coda-identity", "mismatch");
    return void res.status(409).json(error("页面登录身份已变化，请刷新后再操作", null, 409));
  }
  let result;
  let musicDisconnected = true;
  try {
    try {
      await runtime.musicPartner.invalidateSession(identityTokenHash(token));
    } catch { musicDisconnected = false; }
    result = await runtime.logoutSession(token);
  } catch (cause) {
    runtime.http.clearSession(res);
    throw cause;
  }
  runtime.http.clearSession(res);
  res.clearCookie(runtime.relayCookie, { httpOnly: true, secure: runtime.relayCookie.startsWith("__Host-"), sameSite: "lax", path: "/" });
  res.json(success({ ...result, musicDisconnected }));
});
