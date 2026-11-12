import { t } from "@/lib/i18n";
import { readFile } from "@coda/file";
import { join } from "node:path";
import { DefaultResourceLoader, SettingsManager, type ToolDefinition } from "@earendil-works/pi-coding-agent";
import { buildSystemPrompt } from "@/agent/runtime/prompt";
import { loadAgentSkills } from "@/agent/skills";
import { resolveWorkspacePath } from "@/utils/workspace/files";
import { isMemoryEnabled, readDocument } from "@/utils/personalization";
import conf from "@/utils/conf";
import { getRuntimePlatform } from "@/lib/platform";

// promptTools 返回当前可用的工具（有折叠的工具组或按 bot 绑定过滤时），提示词只列这些；重新 reload 后随展开或绑定更新。
// ownerContext 为 false 时（这一轮不是主人发起的，如 QQ 里的其他人、受限设备）提示词不带主人的长期记忆、全局 AGENTS.md、工作区 AGENTS.md 与保存的系统提示词；
// ownerMemory 为 false 时只不带主人的长期记忆（如 QQ 群里的主人回合）。
export async function createAgentResources(
  cwd: string,
  tools: ToolDefinition[],
  settings = SettingsManager.inMemory({ retry: { enabled: false, provider: { maxRetries: 0 } } }),
  instructions = "",
  promptTemplate?: string | (() => string),
  promptTools?: () => ToolDefinition[],
  allowedSkills?: () => ReadonlySet<string> | undefined,
  ownerContext = true,
  ownerMemory = ownerContext,
) {
  // 保存的系统提示词是主人本机的配置；受限设备与非主人回合不读取，避免把主人的提示词带进外部回合。
  const savedPrompt = ownerContext ? conf.get("settings", {}).agentSystemPrompt : undefined;
  const currentPrompt = () => typeof promptTemplate === "function"
    ? promptTemplate()
    : (promptTemplate ?? (typeof savedPrompt === "string" ? savedPrompt : undefined));
  const agentDir = join(cwd, ".agent");
  const { path: agentsPath } = await resolveWorkspacePath(cwd, "AGENTS.md");
  const agentsContent = !ownerContext ? "" : await readFile(agentsPath, "utf8").catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return "";
    throw new Error(t`读取工作区 AGENTS.md 失败：${error.message}`, { cause: error });
  });
  const empty = { content: "" };
  const [globalAgents, memory] = await Promise.all([
    ownerContext ? readDocument("agents") : empty,
    ownerContext && ownerMemory && isMemoryEnabled() ? readDocument("memory") : empty,
  ]);
  const currentSkills = () => {
    const loaded = getRuntimePlatform().mobile ? { skills: [], diagnostics: [] } : loadAgentSkills(cwd, ownerContext ? undefined : "workspace");
    const allowed = allowedSkills?.();
    const filtered = allowed ? loaded.skills.filter(skill => allowed.has(skill.name)) : loaded.skills;
    const active = promptTools?.() ?? tools;
    const sdk = active.some(tool => tool.name === "skillOperator")
      ? { ...loaded, skills: filtered.map(skill => ({ ...skill, disableModelInvocation: true })) }
      : { ...loaded, skills: filtered };
    return { filtered, sdk };
  };
  const resourceLoader = new DefaultResourceLoader({
    cwd,
    agentDir,
    settingsManager: settings,
    noExtensions: true,
    noSkills: true,
    noPromptTemplates: true,
    noThemes: true,
    // ACT: 仅自动载入工作区根目录的 AGENTS.md，关闭 SDK 向父目录和其他指令文件的自动扫描。
    noContextFiles: true,
    agentsFilesOverride: () => ({ agentsFiles: agentsContent.trim() ? [{ path: agentsPath, content: agentsContent.replace(/^\uFEFF/, "") }] : [] }),
    // ACT: 技能正文按需读取；每个会话独立创建 loader，避免 SDK 的会话绑定互相覆盖。
    skillsOverride: () => currentSkills().sdk,
    systemPrompt: "",
    systemPromptOverride: () => [buildSystemPrompt({ systemPrompt: currentPrompt(), tools: promptTools?.() ?? tools, skills: currentSkills().filtered, platform: getRuntimePlatform().os }), instructions].filter(Boolean).join("\n\n"),
    appendSystemPrompt: [
      globalAgents.content.trim() ? `## 全局协作规范（AGENTS.md）\n${globalAgents.content}` : "",
      memory.content.trim() ? `## 全局长期记忆\n以下是跨对话保存的偏好与事实，使用前核对适用项目，以用户本轮要求为准。\n<global_memory>\n${memory.content}\n</global_memory>` : "",
    ].filter(Boolean),
  });
  await resourceLoader.reload();
  return { agentDir, settingsManager: settings, resourceLoader };
}
