import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { OidcError, parseClientBasicAuth } from "@/utils/sso/oidc";

const bodySchema = z.strictObject({
  token: z.string().min(1).max(16384),
  token_type_hint: z.enum(["access_token", "refresh_token"]).optional(),
  client_id: z.string().min(1).max(128).optional(),
});

export default Router().post("/", async (req, res) => {
  const runtime = u.sso.runtime(req);
  const { oidc } = runtime;
  const basic = parseClientBasicAuth(req);
  if (!basic) throw new OidcError("invalid_client", "introspect 仅允许机密客户端访问", 401, "Basic");
  const client = await oidc.authenticateClient(basic.clientId, basic.clientSecret);
  runtime.limitOidcClient(client, "/introspect");
  const parsed = bodySchema.safeParse(req.body ?? {});
  if (!parsed.success) throw new OidcError("invalid_request", "introspect 请求参数无效");
  const body = parsed.data;
  if (body.client_id && body.client_id !== basic.clientId) {
    throw new OidcError("invalid_client", "client_id 不一致", 401, "Basic");
  }
  res.json(await oidc.introspect(client, body.token));
});
