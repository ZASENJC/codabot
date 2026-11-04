import type { ToolDefinition } from "@earendil-works/pi-coding-agent";
import type { QuestionContext } from "@coda/tools-scaffold/runtime";
import { permissionChoices, reviewToolCall } from "@coda/bot";

// 自动审查：每次工具调用先按核心规则判定，需要授权时在对话里弹出授权卡，主人允许后才执行。
// 转达与例行任务没有提问通道，需要授权的操作直接拒绝，由 bot 在回复里请主人确认。
// 每次回复创建一次工具集：“本轮都允许”只记在这里，按工具与审查原因区分，回复结束即失效。
export function reviewTools(tools: ToolDefinition[], question?: QuestionContext): ToolDefinition[] {
  const allowedThisTurn = new Set<string>();
  return tools.map(tool => ({
    ...tool,
    async execute(id, params, signal, onUpdate, ctx) {
      const review = reviewToolCall(tool.name, params);
      const key = review.allow ? "" : `${tool.name}\n${review.reason}`;
      if (!review.allow && !allowedThisTurn.has(key)) {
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
      return tool.execute(id, params, signal, onUpdate, ctx);
    },
  }));
}
