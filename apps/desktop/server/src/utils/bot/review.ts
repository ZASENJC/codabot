import type { ToolDefinition } from "@earendil-works/pi-coding-agent";
import type { QuestionAnswer, QuestionContext } from "@coda/tools-scaffold/runtime";
import { namedByOwner, parsePermissionMode, permissionChoices, reviewToolCall, type IntentCall } from "@coda/bot";
import conf from "@/utils/conf";

// 权限模式由主人在 Coda 输入框里切换，存在应用设置 botPermissionMode，所有 Coda 共用；每次调用时读取，切换后下一次调用即生效。
export function botPermissionMode() {
  return parsePermissionMode(conf.get("settings", {}).botPermissionMode);
}

// 主人本轮的原话（消息或例行任务内容）与意图复核；提问卡上主人填的回答随本轮追加进来。
export type OwnerIntent = {
  words: string[];
  judge(words: readonly string[], call: IntentCall, signal?: AbortSignal): Promise<boolean>;
};

// 提问卡的回答连同问题一起记下，复核时才知道主人答的是什么。
function answerText(params: unknown, answer: QuestionAnswer) {
  if (answer.skipped) return "";
  const { question, fields } = (params ?? {}) as { question?: string; fields?: { field: string; title: string }[] };
  const show = (value: unknown) => Array.isArray(value) ? value.join("、") : String(value);
  const filled = (fields ?? []).filter(field => answer.values?.[field.field] !== undefined)
    .map(field => `${field.title}：${show(answer.values![field.field])}`);
  return [`主人在提问卡上回答「${question ?? ""}」`, ...(filled.length ? filled : [answer.answer])].join("\n");
}

// 自动审查：每次工具调用先按核心规则与当前权限模式判定；硬性禁止的直接拒绝。
// 自动模式下规则要问的，先按主人本轮原话复核，主人已经明确要求的直接执行；其余在对话里弹出授权卡，主人允许后才执行。
// 转达与例行任务没有提问通道，需要授权又没通过复核的操作直接拒绝，由 bot 在回复里请主人确认。
// 每次回复创建一次工具集：“本轮都允许”只记在这里，按工具与审查原因区分，回复结束即失效。
export function reviewTools(tools: ToolDefinition[], question?: QuestionContext, intent?: OwnerIntent): ToolDefinition[] {
  const allowedThisTurn = new Set<string>();
  // 与 intent 共用同一份原话：回复中追加的消息与提问卡回答都记进来，后面的调用据此复核。
  const words = intent?.words ?? [];
  return tools.map(tool => ({
    ...tool,
    async execute(id, params, signal, onUpdate, ctx) {
      const mode = botPermissionMode();
      const review = reviewToolCall(tool.name, params, mode);
      if (!review.allow && review.blocked) throw new Error(`「${tool.label || tool.name}」${review.reason}。不要换别的写法或工具绕过，告诉主人需要自己在终端里执行。`);
      const key = review.allow ? "" : `${tool.name}\n${review.reason}`;
      if (!review.allow && !allowedThisTurn.has(key)) {
        const call = { tool: tool.name, args: params, reason: review.reason };
        const confirmed = mode === "auto" && intent && words.length > 0
          && (namedByOwner(words, call) || await intent.judge(words, call, signal));
        if (!confirmed) {
          const action = `「${tool.label || tool.name}」${review.reason}`;
          if (!question) throw new Error(`${action}，需要主人授权。现在主人不在对话中，先在回复里说明要做什么，等主人在对话里让你做时再执行。`);
          const answer = await question.ask(id, {
            title: "需要你授权", question: `${action}，允许执行吗？`, options: Object.values(permissionChoices), permission: true,
          }, signal);
          if (!answer.skipped && answer.answer === permissionChoices.allowTurn) allowedThisTurn.add(key);
          else if (answer.skipped || answer.answer !== permissionChoices.allow) {
            throw new Error("主人没有允许这次操作，已取消。不要换别的工具绕过，先问主人想怎么做。");
          }
        }
      }
      const result = await tool.execute(id, params, signal, onUpdate, ctx);
      // 主人在提问卡上填的回答也是主人的原话，后面的操作据此复核，不再为同一件事另弹授权卡。
      if (tool.name === "askUser" && result.details && typeof result.details === "object") {
        const text = answerText(params, result.details as QuestionAnswer);
        if (text) words.push(text);
      }
      return result;
    },
  }));
}
