import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({
  ticket: z.string().regex(/^[A-Za-z0-9_-]{43}$/),
  loginNonce: z.string().regex(/^[A-Za-z0-9_-]{43}$/),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const runtime = u.cloud.runtime(req);
  const { ticket, loginNonce } = schema.parse(req.body);
  const result = await runtime.identity.commitCallback(ticket, loginNonce);
  res.clearCookie(runtime.relayCookie, { httpOnly: true, secure: runtime.relayCookie.startsWith("__Host-"), sameSite: "lax", path: "/" });
  res.json(success(runtime.http.replyLogin(res, result)));
});
