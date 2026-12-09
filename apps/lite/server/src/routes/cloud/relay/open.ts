import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import u from "@/utils";

const schema = z.strictObject({
  deviceId: z.uuid(),
  target: z.enum(["home", "coda"]).optional(),
});

// 进入接力：电脑在中继服务上在线并开启接力后，带一次性进入票据整页跳到中继服务，之后的页面与接口都经中继转给电脑。
export default Router().get("/", validateFields(schema.shape, "query"), async (req, res) => {
  const runtime = u.cloud.runtime(req);
  const session = u.cloud.session(req);
  const { deviceId, target } = schema.parse(req.query);
  const accessToken = session.credentials.accessToken;
  if (!await runtime.relay.waitAvailable(accessToken, deviceId)) {
    throw Object.assign(new Error("这台电脑当前没有开启接力，请在“接力”里打开后再试"), { status: 503 });
  }
  const params = new URLSearchParams({ t: runtime.relay.issueEnter(session.userId, deviceId, session.id), ...(target ? { target } : {}) });
  res.set("Cache-Control", "no-store").redirect(302, `${await runtime.relay.origin(accessToken)}/__relay/enter?${params}`);
});
