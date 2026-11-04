import { Router } from "express";
import u from "@/utils";
import { OidcError } from "@/utils/sso/oidc";

export default Router().get("/", async (req, res) => {
  const { oidc } = u.sso.runtime(req);
  const header = req.get("authorization") ?? "";
  const match = /^Bearer\s+(.+)$/i.exec(header);
  if (!match?.[1]) throw new OidcError("invalid_token", "缺少 Bearer 访问令牌", 401);
  res.json(await oidc.userInfo(match[1].trim()));
});
