import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { OidcError, parseClientBasicAuth } from "@/utils/sso/oidc";

const bodySchema = z.strictObject({
  token: z.string().min(1).max(256),
  token_type_hint: z.enum(["refresh_token", "access_token"]).optional(),
  client_id: z.string().min(1).max(128).optional(),
});

export default Router().post("/", async (req, res) => {
  const runtime = u.sso.runtime(req);
  const { oidc } = runtime;
  const parsed = bodySchema.safeParse(req.body ?? {});
  if (!parsed.success) throw new OidcError("invalid_request", "撤销请求参数无效");
  const body = parsed.data;
  const basic = parseClientBasicAuth(req);
  if (basic && body.client_id && basic.clientId !== body.client_id) {
    throw new OidcError("invalid_client", "client_id 不一致", 401, "Basic");
  }
  const clientId = basic?.clientId ?? body.client_id ?? "";
  if (!clientId) throw new OidcError("invalid_client", "缺少 client_id", 401, "Basic");
  const client = await oidc.authenticateClient(clientId, basic?.clientSecret);
  runtime.limitOidcClient(client, "/revoke");
  await oidc.revokeRefreshToken(client, body.token);
  res.json({});
});
