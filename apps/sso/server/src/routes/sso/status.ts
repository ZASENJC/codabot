import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

export default Router().get("/", (req, res) => {
  const runtime = u.sso.runtime(req);
  res.json(success({
    issuer: runtime.oidc.issuer,
    tenants: runtime.sites.tenants.map(item => item.id),
  }));
});
