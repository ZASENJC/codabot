import { isDeepStrictEqual } from "node:util";
import { createHash } from "node:crypto";
import { z } from "zod";
import { getAgentImageReference, getOffloadedImageText, readAgentImage, type AgentImageReference } from "@/agent/runtime/imageAttachments";
import type { HostAgentSession, HostHistory, HostHistoryMessage } from "@coda/agent-kernel";
import { readFile } from "@coda/file";
import { parseFrontmatter } from "@/utils/skills/catalog";
import { formatRuntimeContext, runtimeContextType } from "@/agent/runtime/codaExtension";
import { kernelContentSchema, parseKernelInput, type KernelContent } from "@coda/contracts/kernelEvent";
import type { SessionOptions } from "../sessionOptions";
import { projectedMessages } from "../historyProjection";

export function unsupported(feature: string) {
  return Object.assign(new Error(`当前 codacli 内核无法保留${feature}，请切换到 pi 后继续`), { status: 409, code: "KERNEL_CONTEXT_UNSUPPORTED" });
}

function sections(options: SessionOptions) {
  return options.resources.runtimeContext().map(s => s.trim()).filter(Boolean);
}

export type ToolResultOverride = { callId: string; content: KernelContent[] };
const resultContent = kernelContentSchema.array();

type ToolMessage = Extract<HostHistoryMessage, { role: "toolResult" }>;
type ToolProjection = { original: ToolMessage; projected: ToolMessage; references: (AgentImageReference | undefined)[] };
type ImageRoute = { vision: boolean; target: { kind: string } };
const imageBudget = 20 * 1024 * 1024;
const requestBudget = 32 * 1024 * 1024;
const offloadRecord = z.object({ images: z.array(z.string()), thinking: z.array(z.string()) });

function toolProjections(original: HostHistoryMessage[], projected: HostHistoryMessage[]): ToolProjection[] {
  if (original.length !== projected.length) throw unsupported("改变消息数量的历史投影");
  const results: ToolProjection[] = [];
  for (const [index, before] of original.entries()) {
    const after = projected[index];
    if (before.role !== "toolResult" || after?.role !== "toolResult") {
      if (!isDeepStrictEqual(before, after)) throw unsupported("工具结果正文以外的历史改写");
      continue;
    }
    if (!isDeepStrictEqual(before, { ...after, content: before.content })) throw unsupported("工具结果正文以外的历史改写");
    const trusted = new Map(before.content.flatMap(part => {
      if (!("codaImage" in part)) return [];
      const ref = getAgentImageReference(part);
      if (!ref) throw new Error("历史工具图片附件引用无效");
      return [[ref.id, ref] as const];
    }));
    const references = after.content.map(part => {
      if (!("codaImage" in part)) return;
      const ref = getAgentImageReference(part);
      if (!ref || !isDeepStrictEqual(ref, trusted.get(ref.id))) throw new Error("工具图片引用无效或不属于本次工具结果");
      return ref;
    });
    if (references.some(Boolean) || !isDeepStrictEqual(before.content, after.content)) results.push({ original: before, projected: after, references });
  }
  return results;
}

function requestBytes(messages: HostHistoryMessage[], prompt: string, tools: readonly unknown[]) {
  // Bun 只有宿主投影：预留消息/内容块包装与图片被替换后的路径说明，Rust 仍校验最终协议 JSON。
  return Buffer.byteLength(JSON.stringify([prompt, tools])) + messages.reduce((total, m) => {
    let content: unknown = "content" in m ? m.content : "summary" in m ? m.summary : m.command + m.output;
    if (Array.isArray(content)) content = content.map(part => part.type === "toolCall"
      ? { name: part.name, arguments: JSON.stringify(part.arguments), id: part.id }
      : part.type === "text" ? { type: "text", text: part.text } : part);
    return total + 128 + Buffer.byteLength(JSON.stringify(content)) + (Array.isArray(content) ? content.length * 128 : 0);
  }, 0);
}

function offloadedImages(history: HostHistory, results: ToolProjection[], messages: HostHistoryMessage[],
  prompt: string, tools: readonly unknown[], route: ImageRoute, signal: AbortSignal) {
  const offloaded = new Set<string>();
  for (const entry of history.getBranch()) {
    if (entry.type !== "custom" || entry.customType !== "codaImageOffload") continue;
    const record = offloadRecord.safeParse(entry.data);
    if (!record.success) throw new Error("历史图片卸载记录无效");
    for (const id of record.data.images) offloaded.add(id);
  }
  const sizes = new Map<string, number>();
  for (const result of results) for (const ref of result.references) {
    if (ref && !offloaded.has(ref.id)) sizes.set(ref.id, (sizes.get(ref.id) ?? 0) + 4 * Math.ceil(ref.bytes / 3));
  }
  if (!sizes.size) return offloaded;
  if (!route.vision) throw new Error(route.target.kind === "online"
    ? "账号模型目录尚未声明图像输入，含图片的对话请在开发者设置中切回 pi。"
    : "所选模型未声明图像输入能力，请选择支持图片的模型或新建纯文字对话。");
  const inline = messages.reduce((n, m) => n + ("content" in m && Array.isArray(m.content)
    ? m.content.reduce((sum, part) => sum + (part.type === "image" ? part.data.length : 0), 0) : 0), 0);
  let remaining = [...sizes.values()].reduce((sum, n) => sum + n, 0);
  const max = Math.min(imageBudget - inline, requestBudget - requestBytes(messages, prompt, tools));
  const images: string[] = [];
  for (const [id, size] of sizes) {
    if (remaining <= max) break;
    images.push(id);
    offloaded.add(id);
    remaining -= size;
  }
  if (images.length) {
    signal.throwIfAborted();
    const thinking = messages.flatMap(m => m.role === "assistant" && m.content.some(p => p.type === "thinking")
      ? [createHash("sha256").update(JSON.stringify(m)).digest("hex")] : []);
    history.appendCustomEntry("codaImageOffload", { images, thinking });
  }
  return offloaded;
}

async function toolOverrides(history: HostHistory, cwd: string, original: HostHistoryMessage[], projected: HostHistoryMessage[],
  prompt: string, tools: readonly unknown[], route: ImageRoute, signal: AbortSignal): Promise<ToolResultOverride[]> {
  const results = toolProjections(original, projected);
  const offloaded = results.some(r => r.references.some(Boolean))
    ? offloadedImages(history, results, projected, prompt, tools, route, signal) : new Set<string>();
  const overrides: ToolResultOverride[] = [];
  for (const result of results) {
    const content: KernelContent[] = [];
    for (const [index, part] of result.projected.content.entries()) {
      const ref = result.references[index];
      if (!ref || part.type !== "text") { content.push(part); continue; }
      if (offloaded.has(ref.id)) content.push({ type: "text", text: getOffloadedImageText(ref) });
      else content.push({ type: "text", text: part.text }, await readAgentImage(cwd, ref, signal));
    }
    overrides.push({ callId: result.original.toolCallId, content: parseKernelInput(resultContent, content) });
  }
  return overrides;
}

function checkUserImageHistory(history: HostHistory) {
  const branch = history.getBranch();
  const compact = branch.findLast(row => row.type === "compaction");
  const start = compact ? branch.findIndex(row => row.id === compact.firstKeptEntryId) : 0;
  const selected = branch.slice(Math.max(0, start));
  if (selected.some(row => row.type === "custom" && row.customType === "codaImageAttachment"
    || row.type === "message" && row.message.role === "user" && Array.isArray(row.message.content)
      && row.message.content.some(part => "codaImage" in part))) {
    throw unsupported("旧会话中的用户图片附件引用");
  }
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
      checkUserImageHistory(options.history);
      for (const check of payloadChecks) check();
      runtime = sections(options);
      prompt = options.resources.systemPrompt();
      // 当前快照由宿主生成。原生投影只取所选分支最新一条，并以 user 级别发送。
      options.history.appendCustomMessageEntry(runtimeContextType, formatRuntimeContext(runtime, true), false, { body: runtime.join("\n\n") });
      return prompt;
    },
    check(checkResources: boolean) {
      if (!checkResources) checkUserImageHistory(options.history);
      if (checkResources && (options.resources.systemPrompt() !== prompt || !isDeepStrictEqual(runtime, sections(options)))) throw unsupported("本轮变化的提示词与会话信息");
      for (const check of payloadChecks) check();
    },
    toolResultOverrides(history: HostHistory, tools: readonly unknown[], route: ImageRoute, signal: AbortSignal) {
      const original = projectedMessages(history);
      // 插件即便就地修改输入，也不能修改历史引用或掩盖差异；宿主轨迹则经真实 history 的 pending 队列保存。
      const projected = transforms.length ? transforms.reduce((messages, transform) => transform(messages, history), structuredClone(original)) : original;
      return toolOverrides(history, options.cwd, original, projected, prompt, tools, route, signal);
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
