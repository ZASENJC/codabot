import { realpath } from "@coda/file";
import { botTools, stripThinkingChain } from "@coda/bot";
import { publishGroupStatus } from "./backgroundTurn";
import { join } from "node:path";
import type { HostToolDefinition } from "@coda/agent-kernel";
import type { CanvasContext } from "@coda/tools-scaffold/runtime";
import { createAgentToolContext } from "@/agent/tools";
import { isRestrictedToolPlugin } from "@/agent/tools/restricted";
import { loadTool, validateToolConfig } from "@/utils/plugins/tools";
import { fingerprint } from "@/utils/teams/files";
import { z } from "zod";
import { teamNameSchema, teamResourcePathSchema } from "@coda/teams-scaffold/runtime";
import { getRemoteTeam, readTeam, saveTeamFile } from "@/utils/teams";
import { assertNotBuiltinPlugin } from "@/utils/plugins/builtins";
import { runRemoteTeam } from "@/agent/teams/remote";

export const teamControl = z.discriminatedUnion("action", [
  z.strictObject({ action: z.literal("ownerPost"), group:z.string().regex(/^[\w-]+\.jsonl$/), member:z.string().regex(/^[\w-]+\.jsonl$/), text:z.string().trim().min(1).max(8000) }),
  z.strictObject({ action: z.literal("direct"), group: z.string().regex(/^[\w-]+\.jsonl$/), groupName: z.string().min(1), member: z.string().regex(/^[\w-]+\.jsonl$/), text: z.string().min(1).max(8000), modelId: z.string().min(1), localClient:z.boolean(), cloudRelay:z.strictObject({userId:z.string().min(1),tenant:z.enum(["coda","siteA","siteB"])}).optional() }),
  z.strictObject({ action: z.literal("open"), name: teamNameSchema }),
  z.strictObject({ action: z.literal("resources"), name: teamNameSchema, member: teamNameSchema,
    args: z.strictObject({ action: z.enum(["list", "read", "write"]), path: teamResourcePathSchema.optional(), content: z.string().optional() }) }),
  z.strictObject({ action: z.literal("remote"), name: teamNameSchema, task: z.string().trim().min(1).max(24000), taskId: z.string().min(1).max(512).optional(), contextId: z.string().min(1).max(512).optional() }),
]);

export async function runTeamControl(request: z.output<typeof teamControl>, signal: AbortSignal, progress?: (event: unknown) => void): Promise<unknown> {
  signal.throwIfAborted();
  if (request.action === "ownerPost") return (await import("./groupBus")).deliverOwnerMessage(request.group,request.text,request.member);
  if (request.action === "direct") {
    const { botHome, runBotTurn } = await import("./index");
    const home = await botHome();
    const run = () => runBotTurn(home, request.member, { kind: "group", file: request.group, name: request.groupName, content: request.text, direct: true }, {
      modelId: request.modelId, localClient: request.localClient, signal, resolveDirectory: directory => realpath(directory),
    }, event => { if (event.type === "statusReply") progress?.(event); else if (event.type === "tool" && event.tool.status === "running") progress?.({type:"tool", id:event.tool.id, name:event.tool.name}); });
    if (!request.cloudRelay) return run();
    const { runInCloudRelayContext } = await import("@/utils/mobileLink/cloudRelay");
    return runInCloudRelayContext(request.cloudRelay, run);
  }
  if (request.action === "remote") return (await runRemoteTeam({ ...request, signal })).result;
  if (request.action === "open" && getRemoteTeam(request.name)) return null;
  const { enabled, manifest, files } = await readTeam(request.name);
  if (!enabled) throw new Error("团队已禁用");
  const decode = (path: string) => {
    const bytes = files.get(path);
    if (!bytes) throw new Error("团队资料不存在");
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  };
  const members = Object.fromEntries(Object.entries(manifest.members).map(([name, member]) => [name, {
    tools: member.tools, delegates: member.delegates ?? [], instructions: decode(member.instructions),
    resources: [member.instructions, ...(member.skills ?? []).map(key => `skills/${key}`), ...(member.knowledge ?? []).map(key => `knowledge/${key}`)],
  }]));
  if (request.action === "open") return { name: manifest.name, entry: manifest.entry, members };
  const member = members[request.member];
  if (!member) throw new Error("团队成员不存在");
  const allowed = (path: string) => member.resources.some(root => path === root || path.startsWith(`${root}/`));
  if (request.args.action === "list") return { files: [...files.keys()].filter(allowed) };
  const { path, content } = request.args;
  if (!path || !allowed(path)) throw new Error("资料不属于当前成员的授权范围");
  if (request.args.action === "read") return { path, content: decode(path) };
  if (content === undefined) throw new Error("写入资料需要 content");
  await assertNotBuiltinPlugin("agent", request.name, "修改");
  signal.throwIfAborted();
  await saveTeamFile(request.name, path, content);
  return { path, saved: true };
}

type TeamBinding = { team?: { name: string; member: string }; cwd: string; restricted: boolean; protectedPaths: string[]; botStoreId: string | null };
export async function addPrivateTeamTools(binding: TeamBinding, canvas: CanvasContext | undefined, tools: Map<string, HostToolDefinition>, origins: Map<string, string>): Promise<void> {
  const team = binding.team;
  if (!team) return;
  const { directory, manifest, enabled, files } = await readTeam(team.name);
  const member = manifest.members[team.member];
  if (!enabled || !member) throw new Error("团队或成员不可用");
  const toolFiles = (files: Map<string, Uint8Array>) => new Map([...files].filter(([path]) => path === "team.json" || path.startsWith("tools/")));
  const revision = fingerprint(toolFiles(files));
  for (const [name, config] of Object.entries(manifest.tools ?? {})) {
    if (binding.restricted && isRestrictedToolPlugin(name)) continue;
    const { plugin, metadata } = await loadTool(name, join(directory, "tools"));
    const toolContext = createAgentToolContext(binding.cwd, validateToolConfig(plugin, config), canvas, undefined, true, binding.protectedPaths, binding.botStoreId ?? undefined, undefined, binding.restricted);
    for (const definition of await plugin.createTools(toolContext)) {
      if (member.tools && !member.tools.includes(definition.name)) continue;
      if (tools.has(definition.name) || origins.has(definition.name)) throw new Error("团队工具名称重复");
      origins.set(definition.name, name);
      tools.set(definition.name, { ...definition, promptGuidelines: [...(metadata.prompt ? [metadata.prompt] : []), ...(definition.promptGuidelines ?? [])],
        async execute(...args) {
          const current = await readTeam(team.name);
          if (!current.enabled || fingerprint(toolFiles(current.files)) !== revision) throw new Error("团队工具已变更或停用");
          args[2]?.throwIfAborted();
          return definition.execute(...args);
        },
      });
    }
  }
}

// 须与 crates/codaRuntime/src/tools.rs 的 collabBridgeTool 保持一致。
const collabBridgeNames: ReadonlySet<string> = new Set(Object.values(botTools));
export const collabSchema =z.strictObject({
  file: z.string().regex(/^[\w-]+\.jsonl$/), depth: z.int().nonnegative(), room: z.strictObject({ file: z.string().regex(/^[\w-]+\.jsonl$/), name: z.string().min(1), direct: z.boolean().optional() }).optional(),
  cloudRelay: z.strictObject({ tenant: z.enum(["coda","siteA","siteB"]), userId: z.string().min(1) }).optional(),
});
export async function addCollabTools(binding: { sessionId:string; runId:string; cwd: string; collab?: z.output<typeof collabSchema>; team?: unknown; botStoreId: string | null; modelId: string | null; localClient:boolean; restricted:boolean }, question: import("@coda/tools-scaffold/runtime").QuestionContext | undefined, tools:Map<string,HostToolDefinition>):Promise<void> {
  const collab = binding.collab;
  if (!collab || !binding.botStoreId || binding.team || binding.restricted || !binding.modelId) throw new Error("此上下文不能转达消息");
  const { botHome, listBots, runBotTurn } = await import("./index");
  const { createCollabTools } = await import("./collab");
  const home = await botHome();
  const bots = await listBots(home);
  const self = bots.find(bot => bot.file === collab.file);
  if (!self || self.storeId !== binding.botStoreId) throw new Error("Coda 身份不匹配");
  const room = collab.room && !collab.room.direct ? bots.find(bot => bot.file === collab.room!.file && bot.members?.includes(self.file)) : undefined;
  const modelId = binding.modelId;
  const offered = createCollabTools({ home, self, modelId, localClient: binding.localClient, restricted:false, depth:collab.depth, question,
    resolveDirectory: directory => realpath(directory),
    groupRun:room && { file:room.file, members:bots.filter(bot => bot.file !== self.file && room.members?.includes(bot.file)).map(({file,name}) => ({file,name})) },
    onGroupMemberStatus(member, content, at) {
      const text=stripThinkingChain(content).trim();
      if (text) void publishGroupStatus(self.file,binding.sessionId,binding.runId,{content:text,speaker:member.name,speakerFile:member.file,timestamp:at}).catch(error=>console.error("群成员发言未保存",error));
    },
    async runBot(target, relay, signal, onEvent) {
      const run = () => runBotTurn(home,target,relay,{modelId,localClient:binding.localClient,depth:collab.depth+1,signal,resolveDirectory: directory => realpath(directory)},onEvent);
      if (!collab.cloudRelay) return run();
      const {runInCloudRelayContext} = await import("@/utils/mobileLink/cloudRelay");
      return runInCloudRelayContext(collab.cloudRelay,run);
    },
  });
  // 与旧路径的 createCollabTools 全量对齐；本轮是否开放某个工具由 Rust 的发送者与入口判定（toolsForSender），这里只负责提供实现。
  // onPluginsChange/onPersonaChange/onWorkspaceChange/onMembersChange 不传：设置照常保存，新的工具、提示词与工作目录从下一轮生效。
  for (const tool of offered.filter(tool => collabBridgeNames.has(tool.name))) {
    if (tools.has(tool.name)) throw new Error("协作工具名称重复");
    tools.set(tool.name,tool);
  }
}
