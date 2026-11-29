import { timingSafeEqual } from "node:crypto";
import { Router } from "express";
import { errorFromCause } from "@/lib/responseFormat";
import conf from "@/utils/conf";
import { indexMemories } from "@/utils/memoryVector";
import { getMcpRuntime, reloadMcpRuntime } from "@/utils/mcp/runtime";

// ACT: 桌面外壳的原生路由已接管 /api/settings/*，设置的写入与记忆库配置都在 Rust 完成；这里只剩两件仍在本进程的事：
// 保存成功后通知本进程 conf 监听（中止旧 MCP 控制连接/令牌）并重载 MCP 服务（含按开关对账原生 mcpServer），
// 以及设置页读取向量模型列表时顺带补齐记忆向量（嵌入请求仍由本进程发出）。
// 与接力控制共用外壳每代随机生成的专用令牌：配对设备与接力请求同样从回环进入本进程，来源地址不能区分身份。N4-E/N5 删除。
export default function nativeSettingsControl(token: string) {
  const expected = Buffer.from(token);
  return Router().post("/:op", async (req, res) => {
    const provided = Buffer.from(req.get("x-coda-relay-control") ?? "");
    if (expected.length < 32 || provided.length !== expected.length || !timingSafeEqual(provided, expected)) {
      return void res.sendStatus(403);
    }
    try {
      if (req.params.op === "reloadMcp") {
        conf.events.dispatchEvent(new Event("change"));
        await reloadMcpRuntime();
      } else if (req.params.op === "indexMemories") {
        indexMemories();
      } else if (req.params.op === "mcpRuntime") {
        return void res.json({ ok: true, value: getMcpRuntime() });
      } else {
        return void res.sendStatus(404);
      }
      res.json({ ok: true, value: null });
    } catch (cause) {
      const body = errorFromCause(cause);
      res.json({ ok: false, status: body.code, message: body.message, code: (body.data as { code?: string } | null)?.code });
    }
  });
}
