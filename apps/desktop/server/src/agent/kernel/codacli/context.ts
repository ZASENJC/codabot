import { isDeepStrictEqual } from "node:util";
import type { HostAgentSession, HostHistory } from "@coda/agent-kernel";
import { readFile } from "@coda/file";
import { parseFrontmatter } from "@/utils/skills/catalog";
import { formatRuntimeContext, runtimeContextType } from "@/agent/runtime/codaExtension";
import { memoryHistory } from "../history";
import { type SessionOptions, projectedMessages } from "../pi/session";

export function unsupported(feature: string) {
  return Object.assign(new Error(`当前 codacli 内核无法保留${feature}，请切换到 pi 后继续`), { status: 409, code: "KERNEL_CONTEXT_UNSUPPORTED" });
}

function sections(options: SessionOptions) {
  return options.resources.runtimeContext().map(s => s.trim()).filter(Boolean);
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
    check(history: HostHistory, checkResources: boolean) {
      if (checkResources && (options.resources.systemPrompt() !== prompt || !isDeepStrictEqual(runtime, sections(options)))) throw unsupported("本轮变化的提示词与会话信息");
      for (const check of payloadChecks) check();
      if (!transforms.length) return;
      // 用本分支的内存副本评估裁剪、进度提示与 contextEdit，避免探测本身写入活动文件。
      const shadow = memoryHistory(options.cwd, history.snapshot());
      const leaf = history.getLeafId();
      if (leaf) shadow.branch(leaf); else shadow.resetLeaf();
      const original = projectedMessages(shadow);
      const projected = transforms.reduce((messages, transform) => transform(messages, shadow), original);
      if (!isDeepStrictEqual(original, projected)) throw unsupported("本轮历史裁剪或工具进度提示");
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
