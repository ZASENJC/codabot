import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";
import { formatQuotaToPoints } from "@coda/billing";

export default Router().get("/", async (req, res) => {
  const runtime = u.sso.runtime(req);
  const session = u.sso.session(req);
  if (session.tenant !== "coda") {
    throw Object.assign(new Error("仅 Coda Bot 账号支持积分钱包"), { status: 403 });
  }
  await runtime.database.sql`SELECT "ssoExpireUserAvailablePoints"(${session.userId}::uuid)`;
  const [walletRows, ledgerRows] = await Promise.all([
    runtime.database.sql`SELECT "balance" FROM "wallets" WHERE "userId" = ${session.userId}::uuid` as Promise<{ balance: string }[]>,
    runtime.database.sql`
      SELECT "id", "type", "delta", "balanceAfter", "referenceType", "referenceId", "note", "createdAt"
      FROM "ledger"
      WHERE "userId" = ${session.userId}::uuid
      ORDER BY "createdAt" DESC
      LIMIT 50
    ` as Promise<{
      id: string;
      type: string;
      delta: string;
      balanceAfter: string;
      referenceType: string;
      referenceId: string;
      note: string;
      createdAt: Date;
    }[]>,
  ]);
  res.json(success({
    balance: formatQuotaToPoints(walletRows[0]?.balance ?? "0"),
    ledger: ledgerRows.map(row => ({
      ...row,
      delta: formatQuotaToPoints(row.delta),
      balanceAfter: formatQuotaToPoints(row.balanceAfter),
      createdAt: row.createdAt.getTime(),
    })),
  }));
});
