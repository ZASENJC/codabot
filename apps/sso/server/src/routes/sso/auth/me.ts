import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

export default Router().get("/", async (req, res) => {
  const runtime = u.sso.runtime(req);
  const session = u.sso.session(req);
  const rows = await runtime.database.sql`
    SELECT "email", "emailVerified", "role", "totpEnabled",
           "sealedTotpSecret" IS NOT NULL AS "hasTotp", "sealedPasskey" IS NOT NULL AS "hasPasskey"
    FROM "users"
    WHERE "id" = ${session.userId}::uuid
  ` as {
    email: string | null;
    emailVerified: boolean;
    role: "user" | "admin" | "root";
    totpEnabled: boolean;
    hasTotp: boolean;
    hasPasskey: boolean;
  }[];
  const userRow = rows[0];
  const totpEnabled = userRow?.totpEnabled ?? false;
  res.json(success({
    id: session.userId,
    tenant: session.tenant,
    username: session.profile.username,
    displayName: session.profile.displayName,
    email: userRow?.email ?? null,
    emailVerified: userRow?.emailVerified ?? false,
    role: userRow?.role ?? "user",
    totpEnabled,
    twoFactor: { totp: userRow?.hasTotp ?? false, passkey: userRow?.hasPasskey ?? false },
  }));
});
