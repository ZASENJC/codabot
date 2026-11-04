import { Router } from "express";
import u from "@/utils";

export default Router().get("/", async (req, res) => {
  const { database } = u.sso.runtime(req);
  res.json({ keys: await database.publicJwks() });
});
