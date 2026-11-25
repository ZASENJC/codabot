import { Router } from "express";
import { z } from "zod";
import type { CanvasInfo } from "@coda/tools-scaffold/runtime";
import type { AgentEvent } from "@coda/contracts/agent/types";
import { validateFields } from "@/lib/middleware";
import u from "@/utils";
import { translateError, translateMessage } from "@/lib/i18n";
import { thinkingLevels } from "@coda/contracts/modelReasoning";
import { getAgentModelConfiguration } from "@/agent/runtime/model";

const inputSchema = z.object({
  prompt: z.string().trim(), directory: z.string().min(1),
  attachments: u.agent.agentAttachmentsSchema.optional(),
  mentions: u.agent.agentMentionsSchema.optional(),
  modelId: z.string().min(1),
  thinkingLevel: z.enum(thinkingLevels).optional(),
  // 本会话自选的上下文窗口与最大输出，服务端再按模型上限截取。
  contextWindow: z.number().int().positive().max(10485760).optional(),
  maxOutputTokens: z.number().int().positive().max(1048576).optional(),
  sessionFile: z.string().regex(/^[\w-]+\.jsonl$/).optional(),
  resendFrom: z.string().min(1).max(128).optional(),
  canvas: u.canvas.canvasInfoSchema.optional(),
});

export default Router().post("/", validateFields(inputSchema.shape), async (req, res) => {
  const { directory, canvas, ...options } = req.body as z.infer<typeof inputSchema>;
  const cwd = await u.workspace.resolveWorkspace(req, directory);
  getAgentModelConfiguration("newApi", options.modelId);
  res.set({ "Content-Type": "application/x-ndjson; charset=utf-8", "Cache-Control": "no-cache, no-transform", "X-Accel-Buffering": "no" });
  res.flushHeaders();
  const send = (event: AgentEvent) => {
    if (event.type === "error") event = { ...event, message: translateMessage(event.message) };
    if (event.type === "session") options.sessionFile = event.file;
    u.agent.trackAgentEvent(cwd, options.sessionFile, event);
    if (!res.destroyed) res.write(`${JSON.stringify(event)}\n`);
  };
  const bridge = canvas ? u.canvas.createCanvasContext(cwd, canvas as CanvasInfo, send) : undefined;
  const controller = new AbortController();
  // 本地配对设备只能使用共享目录内的受限工具（同账号接力等同电脑本机）；子 Agent、团队与提问回答都继承这一身份。
  const restricted = u.mobileLink.isPairedDeviceRequest(req);
  const questions = u.question.createQuestionContext(cwd, send, () => controller.abort(), restricted);
  const heartbeat = setInterval(() => {
    if (!res.destroyed && !res.writableEnded && !res.writableNeedDrain) res.write("\n");
  }, 20000);
  const close = () => { clearInterval(heartbeat); bridge?.dispose(); questions.dispose(); controller.abort(); };
  res.once("close", close);
  req.once("aborted", close);
  req.socket.once("close", close);
  const localClient = u.workspace.isLocalWorkspaceRequest(req);
  try {
    await u.agent.run({ ...options, providerId: "newApi", cwd, canvas: bridge?.context, question: questions.context, localClient, clientId: req.get("x-coda-lease"), restricted, signal: controller.signal, onCancel: close }, send);
    send({ type: "done", cancelled: controller.signal.aborted || undefined });
  } catch (error) {
    send(controller.signal.aborted ? { type: "done", cancelled: true }
      : { type: "error", message: error instanceof Error ? translateError(error) : translateMessage("Agent 运行失败") });
  } finally {
    clearInterval(heartbeat);
    res.off("close", close);
    req.off("aborted", close);
    req.socket.off("close", close);
    bridge?.dispose();
    questions.dispose();
    res.end();
  }
});
