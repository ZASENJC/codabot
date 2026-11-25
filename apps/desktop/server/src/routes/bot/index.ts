import { resolve } from "node:path";
import { Router } from "express";
import { withBackgroundActivity } from "@/utils/backgroundActivity";
import { assertDeviceBotFile } from "@/lib/restrictedDevice";
import { z } from "zod";
import type { AgentEvent } from "@coda/contracts/agent/types";
import { validateFields } from "@/lib/middleware";
import { getRuntimePlatform } from "@/lib/platform";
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
  clientRequestId: z.uuid().optional(),
  resendFrom: z.string().min(1).max(128).optional(),
  append: z.boolean().optional(),
  stop: z.boolean().optional(),
  // 群聊里单独传话的成员：不经主持，只交给这一位，只能发文字。
  directTo: u.bot.botFileSchema.optional(),
});

// 错误码随错误事件带给页面（例如追加时回复已结束 ENDED，页面据此改为发新消息）。
function errorCode(error: unknown) {
  const code = (error as { code?: unknown } | undefined)?.code;
  return typeof code === "string" ? { code } : {};
}

// 后台生成：页面断开（切到后台、锁屏、刷新、网络切换）只停止推送，回复照常跑完，页面回来后读取会话续上；只有主人点停止才中止。
// 停止可能早于会话登记（还在准备人设与工具），所以按会话记下本轮的取消函数，停止时一并调用。
// ACT: 取消函数只在当前 Server 进程内有效，多进程部署需共享通道。
type PendingCancel = { restricted: boolean; cancel: () => void };
const pendingCancels = new Map<string, Set<PendingCancel>>();

export default Router().post("/", validateFields(inputSchema.shape), withBackgroundActivity(async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const options = inputSchema.parse(req.body);
  // 只有本地配对设备受限，且映射到独立设备线程；同账号接力等同电脑本机，续写桌面主会话并使用全部工具。页面始终用 botFile 作为会话标识。
  const restricted = u.mobileLink.isPairedDeviceRequest(req);
  const botFile = options.sessionFile;
  const cwd = await u.bot.botHome();
  if (restricted && options.directTo) throw Object.assign(new Error("共享连接不能单独传话"), { status: 403 });
  if (options.stop) {
    const sessionName = restricted ? u.bot.restrictedThreadName(botFile) : botFile;
    // 设备线程可能尚未创建；允许缺失父目录，停止不写文件。
    const { path } = await u.workspaceFile.resolveWorkspacePath(cwd, `.agent/sessions/${sessionName}`, true);
    const active = u.agent.getActiveAgentSession(path);
    const pending = [...(pendingCancels.get(sessionName) ?? [])];
    // 受限设备只能停止自己发起的回合，不能中断电脑本机正在执行的高权限对话。
    if (restricted && ((active && !active.restricted) || pending.some(item => !item.restricted))) {
      throw Object.assign(new Error("共享连接不能停止本机正在进行的对话"), { status: 403 });
    }
    for (const item of pending) {
      if (!restricted || item.restricted) item.cancel();
    }
    await active?.abort();
    res.json({ code: 200, data: null });
    return;
  }
  if (!options.modelId) throw Object.assign(new Error("请先选择模型"), { status: 400 });
  // 附件与媒体引用会进入模型上下文；受限设备不能借这些路径读取 Coda 的会话、登记、清单与共用技能。
  if (restricted) {
    const assertSharedFile = async (path: string) => {
      const target = await u.workspaceFile.resolveWorkspacePath(cwd, path);
      assertDeviceBotFile(cwd, target.path);
    };
    for (const attachment of options.attachments ?? []) await assertSharedFile(attachment.path);
    for (const mention of options.mentions ?? []) {
      const url = mention.value && typeof mention.value === "object" ? (mention.value as { url?: unknown }).url : undefined;
      if (typeof url === "string") await assertSharedFile(url);
    }
  }
  const threadFile = restricted ? await u.bot.ensureRestrictedThread(cwd, botFile) : undefined;
  const requestedConfig = {
    modelId: options.modelId,
    thinkingLevel: options.thinkingLevel,
    contextWindow: options.contextWindow,
    maxOutputTokens: options.maxOutputTokens,
  };
  // 回复中追加只排进正在进行的回复，不用这里选的模型：跳过模型解析（Magpie 模型要读模型目录），
  // 连续追加不必每条都等目录，模型暂时不可用时也不会把追加拒掉。
  const resolvedConfig = options.append ? requestedConfig : await u.bot.resolveRunnableBotModelConfig(cwd, requestedConfig);
  const modelId = resolvedConfig.modelId;
  options.thinkingLevel = resolvedConfig.thinkingLevel;
  options.contextWindow = resolvedConfig.contextWindow;
  options.maxOutputTokens = resolvedConfig.maxOutputTokens;
  getAgentModelConfiguration("newApi", modelId);
  res.set({ "Content-Type": "application/x-ndjson; charset=utf-8", "Cache-Control": "no-cache, no-transform", "X-Accel-Buffering": "no" });
  res.flushHeaders();
  // 受限设备的活跃会话在 devices/ 下，事件跟踪必须用内部路径；对外的 session 事件仍只带 botFile。
  let trackFile = threadFile ?? botFile;
  let receiptId = options.clientRequestId;
  const send = (event: AgentEvent) => {
    if (event.type === "error") event = { ...event, message: translateMessage(event.message) };
    if (event.type === "session") {
      options.sessionFile = event.file;
      if (!threadFile) trackFile = event.file;
    }
    if (receiptId && (event.type === "userMessage" || event.type === "accepted")) {
      const active = u.agent.getActiveAgentSession(resolve(cwd, ".agent/sessions", trackFile));
      active?.history.appendCustomEntry("codaRequestReceipt", { requestId: receiptId, ...(event.type === "userMessage" ? { messageId: event.id } : {}) });
      receiptId = undefined;
    }
    u.agent.trackAgentEvent(cwd, trackFile, event);
    if (!res.destroyed) res.write(`${JSON.stringify(event)}\n`);
  };
  const controller = new AbortController();
  const questions = u.question.createQuestionContext(cwd, send, () => controller.abort(), restricted);
  const workbench = u.bot.createWorkbenchBridge(send);
  const heartbeat = setInterval(() => {
    if (!res.destroyed && !res.writableEnded && !res.writableNeedDrain) res.write("\n");
  }, 20000);
  // 断开后不再有页面执行工作台调用，立即结束等待；提问卡保留在会话里，主人回到对话后照常回答。
  const detach = () => { clearInterval(heartbeat); workbench.dispose(); };
  const cancel = () => { detach(); questions.dispose(); controller.abort(); };
  const pendingEntry: PendingCancel = { restricted, cancel };
  const sessionFile = threadFile ?? botFile;
  const cancels = pendingCancels.get(sessionFile) ?? new Set<PendingCancel>();
  pendingCancels.set(sessionFile, cancels.add(pendingEntry));
  res.once("close", detach);
  req.once("aborted", detach);
  req.socket.once("close", detach);
  const resolveDirectory = (directory: string) => u.workspace.resolveWorkspace(req, directory);
  const localClient = u.workspace.isLocalWorkspaceRequest(req);
  try {
    if (options.directTo) {
      if (options.attachments?.length || options.mentions?.length || options.resendFrom) throw Object.assign(new Error("单独传话只能发文字"), { status: 400 });
      const { directTo, thinkingLevel, contextWindow, maxOutputTokens, prompt } = options;
      const { bot: group, bots } = await u.bot.findBot(cwd, botFile);
      const member = bots.find(item => item.file === directTo);
      if (!member) throw Object.assign(new Error("这位成员已不在了，请刷新后重试"), { status: 404 });
      await u.bot.runDirectTalk({
        home: cwd, group, member, content: prompt, modelId, signal: controller.signal, append: options.append === true,
        runMember: (relay, signal, onEvent) => u.bot.runBotTurn(cwd, directTo, relay, {
          resolveDirectory, modelId, thinkingLevel, contextWindow, maxOutputTokens, localClient, restricted, depth: 1, intent: prompt, signal,
        }, onEvent),
      }, send);
    } else {
      const profile = options.append ? undefined : await u.bot.createBotProfile(cwd, botFile, {
        resolveDirectory, modelId, thinkingLevel: options.thinkingLevel,
        contextWindow: options.contextWindow, maxOutputTokens: options.maxOutputTokens,
        question: questions.context,
        workbench: workbench.bridge, intent: options.prompt, localClient, restricted,
        activeSessionFile: threadFile ?? botFile,
        mainMailboxRequest: getRuntimePlatform().local && localClient && !u.mobileLink.isMobileLinkRequest(req),
      });
      await u.agent.run({
        ...options, sessionFile: threadFile ?? botFile, modelId, profile, providerId: "newApi", cwd, localClient, clientId: req.get("x-coda-lease"), restricted, question: questions.context, signal: controller.signal, onCancel: cancel,
      }, send);
    }
    send({ type: "done", cancelled: controller.signal.aborted || undefined });
  } catch (error) {
    send(controller.signal.aborted ? { type: "done", cancelled: true }
      : { type: "error", message: error instanceof Error ? translateError(error) : translateMessage("Coda 运行失败"), ...errorCode(error) });
  } finally {
    clearInterval(heartbeat);
    cancels.delete(pendingEntry);
    if (!cancels.size && pendingCancels.get(sessionFile) === cancels) pendingCancels.delete(sessionFile);
    res.off("close", detach);
    req.off("aborted", detach);
    req.socket.off("close", detach);
    questions.dispose();
    workbench.dispose();
    res.end();
  }
}));
