import { Router } from "express";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

export default Router().get("/", async (req, res) => {
  u.desktopAccount.guard(req);
  res.json(success(await u.desktopAccountAvatar.readAvatar()));
});
