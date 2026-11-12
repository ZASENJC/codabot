import { z } from "zod";
import type { QuestionAnswer, QuestionContext, QuestionRequest } from "@coda/tools-scaffold/runtime";
import type { AgentEvent } from "@coda/contracts/agent/types";

import { isCloudRelayActive } from "@/utils/mobileLink/cloudRelay";

type PendingQuestion = { cwd: string; restricted: boolean; cloudRelay: boolean; request: QuestionRequest; cancel(): void; finish(result: QuestionAnswer | Error): void };

// ACT: 提问随当前流存活，不设用户答题超时；断开或停止时取消，多进程时需共享通道。
const pendingQuestions = new Map<string, PendingQuestion>();

// restricted 标记提问所属回合是否来自本地配对的受限设备，cloudRelay 标记是否由同账号接力发起（只用账号模型）；
// 回答必须来自同一类请求：受限设备不能替本机回合授权，接力与本机也不能替对方回答授权卡或模型选择卡。
export function createQuestionContext(cwd: string, send: (event: Extract<AgentEvent, { type: "question" }>) => void, onCancel?: () => void, restricted = false) {
  const cloudRelay = isCloudRelayActive();
  const activeQuestions = new Set<string>();
  let disposed = false;
  const context: QuestionContext = {
    async ask(toolCallId, request, signal) {
      if (disposed) throw new Error("提问所属对话已结束");
      signal?.throwIfAborted();
      const callId = crypto.randomUUID();
      return new Promise((resolve, reject) => {
        const finish = (result: QuestionAnswer | Error) => {
          if (!pendingQuestions.delete(callId)) return;
          activeQuestions.delete(callId);
          signal?.removeEventListener("abort", abort);
          if (result instanceof Error) reject(result);
          else resolve(result);
        };
        const abort = () => finish(new Error("提问已取消"));
        pendingQuestions.set(callId, { cwd, restricted, cloudRelay, request, finish, cancel() { onCancel?.(); abort(); } });
        activeQuestions.add(callId);
        signal?.addEventListener("abort", abort, { once: true });
        try { send({ ...request, type: "question", toolCallId, callId }); }
        catch (error) { finish(error instanceof Error ? error : new Error("发送提问失败")); }
      });
    },
  };
  return {
    context,
    dispose() {
      disposed = true;
      for (const callId of activeQuestions) pendingQuestions.get(callId)?.finish(new Error("提问所属对话已结束"));
    },
  };
}

// 提问已回答或取消后，工具可能仍在执行（如授权后的命令），这时不算等待主人回答。
export function isQuestionPending(callId: string) {
  return pendingQuestions.has(callId);
}

export function answerQuestion(cwd: string, callId: string, response: { answer?: string; values?: unknown; cancelled?: boolean; skipped?: boolean }, restricted = false) {
  const pending = pendingQuestions.get(callId);
  // 按 cwd + 来源一起核对：受限设备不能回答本机回合的授权卡，本机页面也不能误答设备回合。
  if (!pending || pending.cwd !== cwd || pending.restricted !== restricted) throw Object.assign(new Error("提问不存在或已结束"), { status: 404 });
  if (pending.cloudRelay !== isCloudRelayActive()) {
    throw Object.assign(new Error(pending.cloudRelay ? "这条提问来自接力设备发起的对话，请在接力设备上回答" : "这条提问来自电脑本机发起的对话，请在电脑上回答"), { status: 409 });
  }
  if (response.cancelled) {
    pending.cancel();
    return;
  }
  if (response.skipped) {
    const result: QuestionAnswer = { answer: "用户跳过了本次提问", skipped: true };
    pending.finish(result);
    return result;
  }
  const fields = pending.request.fields;
  let result: QuestionAnswer;
  if (fields?.length) {
    const shape = Object.fromEntries(fields.map(field => {
      let schema: z.ZodType = z.string().trim().max(8000);
      if (field.type === "inputNumber") schema = z.number();
      else if (field.type === "switch") schema = z.boolean();
      else if (["radio", "select"].includes(field.type)) schema = z.enum(field.options!);
      else if (field.type === "checkbox") schema = z.array(z.enum(field.options!)).max(field.options!.length)
        .refine(value => new Set(value).size === value.length, "选项不能重复");
      if (field.required) schema = schema.refine(value => value !== "" && (!Array.isArray(value) || value.length > 0), `${field.title}不能为空`);
      else schema = z.preprocess(value => value === "" || value === null ? undefined : value, schema.optional());
      return [field.field, schema];
    }));
    const parsed = z.strictObject(shape).safeParse(response.values);
    if (!parsed.success) throw Object.assign(new Error("请按要求填写表单"), { status: 400 });
    const values = parsed.data as NonNullable<QuestionAnswer["values"]>;
    const answer = fields.filter(field => values[field.field] !== undefined).map(field => {
      const value = values[field.field];
      return `${field.title}：${Array.isArray(value) ? value.join("、") : typeof value === "boolean" ? value ? "是" : "否" : value}`;
    }).join("\n");
    result = { answer: answer || "未填写可选项", values };
  } else {
    const parsed = z.string().trim().min(1).max(8000).safeParse(response.answer);
    if (!parsed.success) throw Object.assign(new Error("请输入回答"), { status: 400 });
    result = { answer: parsed.data };
  }
  pending.finish(result);
  return result;
}
