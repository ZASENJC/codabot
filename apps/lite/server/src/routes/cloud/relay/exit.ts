import { Router } from "express";
import u from "@/utils";

// 断开接力：回到线上 Web 工作台，桌面上的工程不受影响。
export default Router().get("/", (req, res) => {
  const { relayCookie } = u.cloud.runtime(req);
  res.clearCookie(relayCookie, { httpOnly: true, secure: relayCookie.startsWith("__Host-"), sameSite: "lax", path: "/" });
  res.redirect(302, "/");
});
