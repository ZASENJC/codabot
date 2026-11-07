import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import u from "@/utils";

const schema = z.strictObject({
  deviceId: z.uuid(),
  target: z.enum(["home", "coda"]).optional(),
});

// 进入接力：按管理员设置的链路整页切到所选电脑的工作台。服务器链路记住所选电脑后由本服务转发；
// Worker 链路带一次性进入票据跳到 Worker，之后的页面与接口都经 Worker 转给电脑。
export default Router().get("/", validateFields(schema.shape, "query"), async (req, res) => {
  const runtime = u.cloud.runtime(req);
  const session = u.cloud.session(req);
  const { deviceId, target } = schema.parse(req.query);
  const hash = target === "coda" ? "#/coda" : "#/home";
  const route = await runtime.relay.route(session.credentials.accessToken);
  if (!await runtime.relay.waitAvailable(session.userId, deviceId, route.mode)) {
    throw Object.assign(new Error("这台电脑当前没有开启接力，请在“接力”里打开后再试"), { status: 503 });
  }
  if (route.mode === "worker") {
    const ticket = runtime.relay.issueEnter(session.userId, deviceId, session.id);
    const params = new URLSearchParams({ t: ticket, ...(target ? { target } : {}) });
    res.set("Cache-Control", "no-store").redirect(302, `${route.workerOrigin}/__relay/enter?${params}`);
    return;
  }
  res.cookie(runtime.relayCookie, deviceId, { httpOnly: true, secure: runtime.relayCookie.startsWith("__Host-"), sameSite: "lax", path: "/" });
  res.redirect(302, `/?relay=1${hash}`);
});
