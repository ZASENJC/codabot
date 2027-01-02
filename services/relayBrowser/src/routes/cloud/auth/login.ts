import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@coda/server-kit/middleware";
import { runtimeFor } from "@/runtime";

const querySchema = z.object({
  login_nonce: z.string().regex(/^[A-Za-z0-9_-]{43}$/),
  prompt: z.enum(["select_account", "login"]).optional(),
});

export default Router().get("/", validateFields(querySchema.shape, "query"), async (req, res) => {
  const runtime = runtimeFor(req);
  const { login_nonce, prompt } = querySchema.parse(req.query);
  const { authorizeUrl } = await runtime.identity.beginLogin(login_nonce, prompt);
  res.redirect(302, authorizeUrl);
});
