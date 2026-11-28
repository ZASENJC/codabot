import { timingSafeEqual } from "node:crypto";
import { Router } from "express";
import { z } from "zod";
import { errorFromCause } from "@/lib/responseFormat";
import { getCloudRelayStatus, updateCloudRelayConfig } from "./cloudRelay";

// 与 routes/desktop/relay/config.ts 同一输入结构。
const configSchema = z.strictObject({
  autoStart: z.boolean().optional(),
  primaryWorkspace: z.boolean().optional(),
  primaryDirectory: z.string().max(4096).optional(),
});

// ACT: 桌面外壳的原生路由已接管 /api/desktop/relay/*，接力状态与 cloudRelay 配置的唯一写者仍是本进程。
// 这里只给外壳进程内的受信适配器读写；N4-I 把接力收进 Rust 后整体删除。
// 配对设备与接力请求同样从回环进入本进程，来源地址不能区分身份，只认外壳本代经启动握手交付的专用令牌。
export default function nativeRelayControl(token: string) {
  const expected = Buffer.from(token);
  return Router().post("/:op", async (req, res) => {
    const provided = Buffer.from(req.get("x-coda-relay-control") ?? "");
    if (expected.length < 32 || provided.length !== expected.length || !timingSafeEqual(provided, expected)) {
      return void res.sendStatus(403);
    }
    try {
      const value = req.params.op === "status" ? getCloudRelayStatus()
        : req.params.op === "config" ? await updateCloudRelayConfig(configSchema.parse(req.body))
          : undefined;
      if (value === undefined) return void res.sendStatus(404);
      res.json({ ok: true, value });
    } catch (cause) {
      const body = errorFromCause(cause);
      res.json({ ok: false, status: body.code, message: body.message, code: (body.data as { code?: string } | null)?.code });
    }
  });
}
