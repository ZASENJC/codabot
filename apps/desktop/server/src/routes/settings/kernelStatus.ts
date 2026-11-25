import { Router } from "express";
import { success } from "@/lib/responseFormat";
import { getCodacliAvailability } from "@/agent/kernel";
import u from "@/utils";

export default Router().get("/", async (req, res) => {
  u.desktopAccount.guard(req);
  res.set("Cache-Control", "no-store").json(success(await getCodacliAvailability()));
});
