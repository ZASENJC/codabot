import { isDeepStrictEqual } from "node:util";
import type { HostAgentSession, HostHistory, HostHistoryMessage } from "@coda/agent-kernel";
import { readFile } from "@coda/file";
import { parseFrontmatter } from "@/utils/skills/catalog";
import { formatRuntimeContext, runtimeContextType } from "@/agent/runtime/codaExtension";
import { kernelContentSchema, parseKernelInput, type KernelContent } from "@coda/contracts/kernelEvent";
import { type SessionOptions, projectedMessages } from "../pi/session";

export function unsupported(feature: string) {
  return Object.assign(new Error(`当前 codacli 内核无法保留${feature}，请切换到 pi 后继续`), { status: 409, code: "KERNEL_CONTEXT_UNSUPPORTED" });
}

function sections(options: SessionOptions) {
  return options.resources.runtimeContext().map(s => s.trim()).filter(Boolean);
}

export type ToolResultOverride = { callId: string; content: KernelContent[] };
const resultContent = kernelContentSchema.array();

function changedToolResults(original: HostHistoryMessage[], projected: HostHistoryMessage[]): ToolResultOverride[] {
  if (original.length !== projected.length) throw unsupported("改变消息数量的历史投影");
  const overrides: ToolResultOverride[] = [];
  for (const [index, before] of original.entries()) {
    const after = projected[index];
    if (isDeepStrictEqual(before, after)) continue;
    if (before.role !== "toolResult" || after?.role !== "toolResult"
      || !isDeepStrictEqual(before, { ...after, content: before.content })) throw unsupported("工具结果正文以外的历史改写");
    overrides.push({ callId: before.toolCallId, content: parseKernelInput(resultContent, after.content) });
  }
  return overrides;
}

export function kernelContext(options: SessionOptions) {
  const transforms: Parameters<HostAgentSession["transformMessages"]>[0][] = [];
  const payloadChecks: (() => void)[] = [];
  let runtime: string[] = [];
  let prompt = "";
  return {
    transformMessages(transform: Parameters<HostAgentSession["transformMessages"]>[0]) { transforms.push(transform); },
    transformPayload(_transform: Parameters<HostAgentSession["transformPayload"]>[0], check?: () => void) {
      payloadChecks.push(check ?? (() => { throw unsupported("此请求的模型载荷转换"); }));
    },
    prepare() {
      for (const check of payloadChecks) check();
      runtime = sections(options);
      prompt = options.resources.systemPrompt();
      // 当前快照由宿主生成。原生投影只取所选分支最新一条，并以 user 级别发送。
      options.history.appendCustomMessageEntry(runtimeContextType, formatRuntimeContext(runtime, true), false, { body: runtime.join("\n\n") });
      return prompt;
    },
    check(checkResources: boolean) {
      if (checkResources && (options.resources.systemPrompt() !== prompt || !isDeepStrictEqual(runtime, sections(options)))) throw unsupported("本轮变化的提示词与会话信息");
      for (const check of payloadChecks) check();
    },
    get hasTransforms() { return transforms.length > 0; },
    toolResultOverrides(history: HostHistory) {
      if (!transforms.length) return [];
      const original = projectedMessages(history);
      // 插件即便就地修改输入，也不能修改历史引用或掩盖差异；宿主轨迹则经真实 history 的 pending 队列保存。
      const projected = transforms.reduce((messages, transform) => transform(messages, history), structuredClone(original));
      return changedToolResults(original, projected);
    },
  };
}

export async function expandSkill(text: string, options: SessionOptions, expand: boolean, signal: AbortSignal) {
  if (!expand || !text.startsWith("/skill:")) return text;
  const [command, ...rest] = text.split(" ");
  const skill = options.resources.skills?.().skills.find(item => item.name === command!.slice(7));
  if (!skill) throw unsupported("未在当前技能目录登记的技能命令");
  const { body } = parseFrontmatter(await readFile(skill.filePath, { encoding: "utf8", signal }));
  const args = rest.join(" ").trim();
  return `<skill name="${skill.name}" location="${skill.filePath}">\nReferences are relative to ${skill.baseDir}.\n\n${body}\n</skill>${args ? `\n\n${args}` : ""}`;
}
