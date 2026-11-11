import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

export default Router().get("/", (req, res) => {
  const session = u.cloud.session(req);
  const device = Boolean(res.locals.deviceToken);
  res.json(success({
    id: session.userId,
    username: session.profile.username,
    displayName: session.profile.displayName,
    issuer: session.profile.issuer,
    ...(session.profile.tenant ? { tenant: session.profile.tenant } : {}),
    ...(device ? { session: { userId: session.userId, profile: session.profile, credentials: session.credentials, expiresAt: session.expiresAt } } : {}),
  }));
});
