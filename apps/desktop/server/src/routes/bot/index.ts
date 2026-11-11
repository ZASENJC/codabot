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
  prompt: z.string().trim().default(""),
  attachments: u.agent.agentAttachmentsSchema.optional(),
  mentions: u.agent.agentMentionsSchema.optional(),
  modelId: z.string().min(1).optional(),
  thinkingLevel: z.enum(thinkingLevels).optional(),
  // 本会话自选的上下文窗口与最大输出，服务端再按模型上限截取。
  contextWindow: z.number().int().positive().max(10485760).optional(),
  maxOutputTokens: z.number().int().positive().max(1048576).optional(),
  sessionFile: u.bot.botFileSchema,
  resendFrom: z.string().min(1).max(128).optional(),
  append: z.boolean().optional(),
  stop: z.boolean().optional(),
  // 群聊里单独传话的成员：不经主持，只交给这一位，只能发文字。
  directTo: u.bot.botFileSchema.optional(),
});

// 后台生成：页面断开（切到后台、锁屏、刷新、网络切换）只停止推送，回复照常跑完，页面回来后读取会话续上；只有主人点停止才中止。
// 停止可能早于会话登记（还在准备人设与工具），所以按会话记下本轮的取消函数，停止时一并调用。
// ACT: 取消函数只在当前 Server 进程内有效，多进程部署需共享通道。
const pendingCancels = new Map<string, Set<() => void>>();

export default Router().post("/", validateFields(inputSchema.shape), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const options = inputSchema.parse(req.body);
  const cwd = await u.bot.botHome();
  if (options.stop) {
    const { path } = await u.workspaceFile.resolveWorkspacePath(cwd, `.agent/sessions/${options.sessionFile}`);
    for (const cancel of pendingCancels.get(options.sessionFile) ?? []) cancel();
    await u.agent.getActiveAgentSession(path)?.abort();
    res.json({ code: 200, data: null });
    return;
  }
  if (!options.modelId) throw Object.assign(new Error("请先选择模型"), { status: 400 });
  const modelId = options.modelId;
  getAgentModelConfiguration("newApi", modelId);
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
  // 断开后不再有页面执行工作台调用，立即结束等待；提问卡保留在会话里，主人回到对话后照常回答。
  const detach = () => { clearInterval(heartbeat); workbench.dispose(); };
  const cancel = () => { detach(); questions.dispose(); controller.abort(); };
  const sessionFile = options.sessionFile;
  const cancels = pendingCancels.get(sessionFile) ?? new Set<() => void>();
  pendingCancels.set(sessionFile, cancels.add(cancel));
  res.once("close", detach);
  req.once("aborted", detach);
  req.socket.once("close", detach);
  const resolveDirectory = (directory: string) => u.workspace.resolveWorkspace(req, directory);
  const localClient = u.workspace.isLocalWorkspaceRequest(req);
  try {
    if (options.directTo) {
      if (options.attachments?.length || options.mentions?.length || options.append || options.resendFrom) throw Object.assign(new Error("单独传话只能发文字"), { status: 400 });
      const { directTo, thinkingLevel, prompt } = options;
      const { bot: group, bots } = await u.bot.findBot(cwd, options.sessionFile);
      const member = bots.find(item => item.file === directTo);
      if (!member) throw Object.assign(new Error("这位成员已不在了，请刷新后重试"), { status: 404 });
      await u.bot.runDirectTalk({
        home: cwd, group, member, content: prompt, modelId, signal: controller.signal,
        runMember: (relay, signal, onEvent) => u.bot.runBotTurn(cwd, directTo, relay, { resolveDirectory, modelId, thinkingLevel, localClient, depth: 1, intent: prompt, signal }, onEvent),
      }, send);
    } else {
      const profile = options.append ? undefined : await u.bot.createBotProfile(cwd, options.sessionFile, {
        resolveDirectory, modelId, thinkingLevel: options.thinkingLevel, question: questions.context,
        workbench: workbench.bridge, intent: options.prompt, localClient,
      });
      await u.agent.run({
        ...options, modelId, profile, providerId: "newApi", cwd, localClient, question: questions.context, signal: controller.signal, onCancel: cancel,
      }, send);
    }
    send({ type: "done", cancelled: controller.signal.aborted || undefined });
  } catch (error) {
    send(controller.signal.aborted ? { type: "done", cancelled: true }
      : { type: "error", message: error instanceof Error ? translateError(error) : translateMessage("Coda 运行失败") });
  } finally {
    clearInterval(heartbeat);
    cancels.delete(cancel);
    if (!cancels.size && pendingCancels.get(sessionFile) === cancels) pendingCancels.delete(sessionFile);
    res.off("close", detach);
    req.off("aborted", detach);
    req.socket.off("close", detach);
    questions.dispose();
    workbench.dispose();
    res.end();
  }
});
