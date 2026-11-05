import { Router } from "express";
import { z } from "zod";
import type { AgentEvent } from "@coda/contracts/agent/types";
import { validateFields } from "@/lib/middleware";
import u from "@/utils";
import { translateError, translateMessage } from "@/lib/i18n";
import { thinkingLevels } from "@coda/contracts/modelReasoning";
import { getAgentModelConfiguration } from "@/agent/runtime/model";

// 与 bot 对话：每个 bot 是 Coda 工作区中的一个会话，不接受页面指定目录；操作 Work 工作台时经本轮对话流交给本页在后台执行。
const inputSchema = z.object({
  prompt: z.string().trim(),
  attachments: u.agent.agentAttachmentsSchema.optional(),
  mentions: u.agent.agentMentionsSchema.optional(),
  modelId: z.string().min(1),
  thinkingLevel: z.enum(thinkingLevels).optional(),
  sessionFile: u.bot.botFileSchema,
  resendFrom: z.string().min(1).max(128).optional(),
});

export default Router().post("/", validateFields(inputSchema.shape), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const options = req.body as z.infer<typeof inputSchema>;
  const cwd = await u.bot.botHome();
  getAgentModelConfiguration("newApi", options.modelId, options.thinkingLevel);
  res.set({ "Content-Type": "application/x-ndjson; charset=utf-8", "Cache-Control": "no-cache, no-transform", "X-Accel-Buffering": "no" });
  res.flushHeaders();
  const send = (event: AgentEvent) => {
    if (event.type === "error") event = { ...event, message: translateMessage(event.message) };
    if (event.type === "session") options.sessionFile = event.file;
    u.agent.trackAgentEvent(cwd, options.sessionFile, event);
    if (!res.destroyed) res.write(`${JSON.stringify(event)}\n`);
  };
  const controller = new AbortController();
  const questions = u.question.createQuestionContext(cwd, send, () => controller.abort());
  const workbench = u.bot.createWorkbenchBridge(send);
  const heartbeat = setInterval(() => {
    if (!res.destroyed && !res.writableEnded && !res.writableNeedDrain) res.write("\n");
  }, 20000);
  const close = () => { clearInterval(heartbeat); questions.dispose(); workbench.dispose(); controller.abort(); };
  res.once("close", close);
  req.once("aborted", close);
  req.socket.once("close", close);
  try {
    const profile = await u.bot.createBotProfile(cwd, options.sessionFile, {
      resolveDirectory: directory => u.workspace.resolveWorkspace(req, directory),
      modelId: options.modelId, thinkingLevel: options.thinkingLevel, question: questions.context, workbench: workbench.bridge, intent: options.prompt,
    });
    await u.agent.run({ ...options, profile, providerId: "newApi", cwd, question: questions.context, signal: controller.signal, onCancel: close }, send);
    send({ type: "done" });
  } catch (error) {
    send({ type: "error", message: error instanceof Error ? translateError(error) : translateMessage("Coda 运行失败") });
  } finally {
    clearInterval(heartbeat);
    res.off("close", close);
    req.off("aborted", close);
    req.socket.off("close", close);
    questions.dispose();
    workbench.dispose();
    res.end();
  }
});
