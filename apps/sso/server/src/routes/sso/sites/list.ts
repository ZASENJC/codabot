import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

export default Router().get("/", async (req, res) => {
  const runtime = u.sso.runtime(req);
  res.json(success(await Promise.all(runtime.sites.tenants.map(async tenant => {
    try {
      return { id: tenant.id, label: tenant.label, available: true, options: await runtime.identity.options(tenant.id) };
    } catch {
      return { id: tenant.id, label: tenant.label, available: false, options: null };
    }
  }))));
});
