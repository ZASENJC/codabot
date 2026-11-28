import { Router } from "express";
import { errorFromCause } from "@/lib/responseFormat";
import { getCloudRelayStatus, updateCloudRelayConfig } from "./cloudRelay";

// ACT: 桌面外壳的原生路由已接管 /api/desktop/relay/*，接力状态与 cloudRelay 配置的唯一写者仍是本进程。
// 这里只给外壳进程内的受信适配器读写，经 `/_control/` 前缀不会被公开入口转发；N4-I 把接力收进 Rust 后整体删除。
export default Router().post("/:op", async (req, res) => {
  const local = ["127.0.0.1", "::1", "::ffff:127.0.0.1"].includes(req.socket.remoteAddress ?? "");
  if (!local) return void res.sendStatus(403);
  try {
    const value = req.params.op === "status" ? getCloudRelayStatus()
      : req.params.op === "config" ? await updateCloudRelayConfig(req.body)
        : undefined;
    if (value === undefined) return void res.sendStatus(404);
    res.json({ ok: true, value });
  } catch (cause) {
    const body = errorFromCause(cause);
    res.json({ ok: false, status: body.code, message: body.message, code: (body.data as { code?: string } | null)?.code });
  }
});
