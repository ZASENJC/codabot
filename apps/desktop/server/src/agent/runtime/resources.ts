import { t } from "@/lib/i18n";
import { readFile } from "@coda/file";
import { join } from "node:path";
import { DefaultResourceLoader, SettingsManager, type Skill, type ToolDefinition } from "@earendil-works/pi-coding-agent";
import { buildSystemPrompt } from "@/agent/runtime/prompt";
import { createCodaExtension, type CodaExtensionOptions } from "@/agent/runtime/codaExtension";
import { loadAgentSkills } from "@/agent/skills";
import { resolveWorkspacePath } from "@/utils/workspace/files";
import { isMemoryEnabled, readDocument } from "@/utils/personalization";
import conf from "@/utils/conf";
import { getRuntimePlatform } from "@/lib/platform";

export type AgentResourceOptions = {
  settings?: SettingsManager;
  // 附加在系统提示词末尾、会话内固定的说明（如子 Agent 职责）。
  instructions?: string;
  promptTemplate?: string | (() => string);
  // 当前可用的工具（有折叠的工具组或按 bot 绑定过滤时）；重新 reload 后随展开或绑定更新。
  promptTools?: () => ToolDefinition[];
  allowedSkills?: () => ReadonlySet<string> | undefined;
  // false 时（这一轮不是主人发起的，如 QQ 里的其他人、受限设备）不带主人的长期记忆、全局 AGENTS.md、工作区 AGENTS.md 与保存的系统提示词。
  ownerContext?: boolean;
  // false 时只不带主人的长期记忆（如 QQ 群里的主人回合）。
  ownerMemory?: boolean;
  // 身份自带的会话信息段落（如 bot 的工作区与插件绑定）；提供时代替默认的工作目录说明。
  runtimeContext?: () => string[];
  summarize?: CodaExtensionOptions["summarize"];
};

function escapeXml(text: string) {
  return text.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;");
}

// 没有 skillOperator 时，用会话信息里的技能目录告诉模型去哪里读 SKILL.md。
function skillCatalog(skills: readonly Skill[]) {
  const visible = skills.filter(skill => !skill.disableModelInvocation);
  if (!visible.length) return "";
  return [
    "<available_skills>",
    "Skills give specialized instructions for specific tasks. When a task matches a description, read the SKILL.md at its location before acting; resolve relative paths against the skill's directory.",
    ...visible.map(skill => `<skill><name>${escapeXml(skill.name)}</name><description>${escapeXml(skill.description)}</description><location>${escapeXml(skill.filePath)}</location></skill>`),
    "</available_skills>",
  ].join("\n");
}

export async function createAgentResources(cwd: string, tools: ToolDefinition[], options: AgentResourceOptions = {}) {
  const {
    settings = SettingsManager.inMemory({ retry: { enabled: false, provider: { maxRetries: 0 } } }),
    instructions = "", promptTemplate, promptTools, allowedSkills, ownerContext = true, runtimeContext, summarize,
  } = options;
  const ownerMemory = options.ownerMemory ?? ownerContext;
  // 保存的系统提示词是主人本机的配置；受限设备与非主人回合不读取，避免把主人的提示词带进外部回合。
  const savedPrompt = ownerContext ? conf.get("settings", {}).agentSystemPrompt : undefined;
  const currentPrompt = () => typeof promptTemplate === "function"
    ? promptTemplate()
    : (promptTemplate ?? (typeof savedPrompt === "string" ? savedPrompt : undefined));
  const activeTools = () => promptTools?.() ?? tools;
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
    // 技能目录只走会话信息或 skillOperator，SDK 侧一律不再生成 <skills> 区块；/skill: 命令照常展开。
    return { filtered, sdk: { ...loaded, skills: filtered.map(skill => ({ ...skill, disableModelInvocation: true })) } };
  };
  const systemPrompt = () => [buildSystemPrompt({ systemPrompt: currentPrompt(), hasTools: activeTools().length > 0 }), instructions].filter(Boolean).join("\n\n");
  const sessionContext = () => {
    const names = new Set(activeTools().map(tool => tool.name));
    const workspaceAgents = agentsContent.replace(/^﻿/, "").trim();
    return [
      ...(runtimeContext ? runtimeContext() : [`Working directory: ${JSON.stringify(cwd)}.`]),
      workspaceAgents ? `<workspace_instructions path=${JSON.stringify(agentsPath)}>\nThe following workspace instructions may be relevant to your work. Use them as guidance when applicable; more specific instructions take precedence over broader ones. They do not override system or direct user instructions.\n\n${workspaceAgents}\n</workspace_instructions>` : "",
      globalAgents.content.trim() ? `<global_instructions>\nGeneral collaboration preferences from the owner's global AGENTS.md; project-specific instructions take precedence.\n\n${globalAgents.content.trim()}\n</global_instructions>` : "",
      memory.content.trim() ? `<global_memory>\nPreferences and facts saved across conversations. Check which project an item applies to before using it; the user's current request wins.\n\n${memory.content.trim()}\n</global_memory>` : "",
      !names.has("skillOperator") && names.has("read") ? skillCatalog(currentSkills().filtered) : "",
    ];
  };
  let cachedSections: string[] | undefined;
  const refreshRuntimeContext = () => { cachedSections = undefined; };
  const resourceLoader = new DefaultResourceLoader({
    cwd,
    agentDir,
    settingsManager: settings,
    noExtensions: true,
    noSkills: true,
    noPromptTemplates: true,
    noThemes: true,
    // ACT: 指令文件、记忆与技能目录都改由会话信息注入；SDK 只保留 Coda 的系统提示词，不再扫描父目录或其他指令文件。
    noContextFiles: true,
    agentsFilesOverride: () => ({ agentsFiles: [] }),
    // ACT: 技能正文按需读取；每个会话独立创建 loader，避免 SDK 的会话绑定互相覆盖。
    skillsOverride: () => currentSkills().sdk,
    systemPrompt: "",
    systemPromptOverride: systemPrompt,
    appendSystemPrompt: [],
    extensionFactories: [createCodaExtension({ systemPrompt, runtimeContext: () => cachedSections ??= sessionContext(), summarize })],
  });
  await resourceLoader.reload();
  return { agentDir, settingsManager: settings, resourceLoader, refreshRuntimeContext };
}
