import type { NextFunction, Request, Response } from "express";
import type { z } from "zod";
import type { cloudAiInputSchema } from "@/utils/cloud/ai";
import { runtime, session, access } from "@/utils/cloud";

// 文本生成以 SSE 返回 text、reasoning、done、error 事件；云端接口与线上 Web 工作台接口共用。
export async function streamCloudAi(req: Request, res: Response, next: NextFunction, input: z.infer<typeof cloudAiInputSchema>) {
  const controller = new AbortController();
  let heartbeat: ReturnType<typeof setInterval> | undefined;
  const close = () => { clearInterval(heartbeat); controller.abort(); };
  res.once("close", close);
  req.once("aborted", close);
  req.socket.once("close", close);
  let run: Awaited<ReturnType<ReturnType<typeof runtime>["ai"]["start"]>> | undefined;
  const send = (event: object) => {
    if (!res.destroyed && !res.writableEnded) res.write(`data: ${JSON.stringify(event)}\n\n`);
  };
  try {
    run = await runtime(req).ai.start(session(req), input, access(req, "produce"), controller);
    res.set({ "Content-Type": "text/event-stream; charset=utf-8", "Cache-Control": "no-cache, no-transform", "X-Accel-Buffering": "no" });
    res.flushHeaders();
    // ACT: Bun 静默 SSE 可能迟迟不上报断开；1 秒心跳让本机代理及时发现并级联取消。
    heartbeat = setInterval(() => {
      if (!res.destroyed && !res.writableEnded && !res.writableNeedDrain) res.write(": keepalive\n\n");
    }, 1000);
    for await (const event of run.stream) {
      if (event.type === "text_delta" || event.type === "thinking_delta") {
        run.markOutput();
        send({ type: event.type === "text_delta" ? "text" : "reasoning", delta: event.delta });
      } else if (event.type === "toolcall_start" || event.type === "toolcall_delta" || event.type === "toolcall_end") {
        run.markOutput();
      }
    }
    const message = await run.stream.result();
    if (message.stopReason === "error" || message.stopReason === "aborted") throw new Error("模型请求未完成");
    await run.succeed(message);
    send({ type: "done", message });
  } catch (error) {
    if (!run) { next(error); return; }
    await run.fail(error).catch(() => {});
    send({ type: "error", message: run.errorMessage() });
  } finally {
    if (run) await run.fail().catch(() => {});
    clearInterval(heartbeat);
    res.off("close", close);
    req.off("aborted", close);
    req.socket.off("close", close);
    if (run && !res.destroyed && !res.writableEnded) res.end();
  }
}
