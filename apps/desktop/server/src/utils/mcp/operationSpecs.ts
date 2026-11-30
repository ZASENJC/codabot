// 纯应用操作元数据与参数声明模块（无副作用，可供运行时与 build.rs 共同导入）。
import { z } from "zod";
import { allBotAvatarIds } from "@coda/bot";
import { toolNameSchema } from "@coda/tools-scaffold/runtime";
import { thinkingLevels } from "@coda/contracts/modelReasoning";

export const maxAssetOperationBytes = 20 * 1024 * 1024;
const directory = z.string().min(1).max(4096);
const path = z.string().min(1).max(4096);
const pluginName = z.string().regex(/^[a-z][a-zA-Z0-9]*$/);
const skillName = z.string().min(1).max(1024);
const skillPath = z.string().min(1).max(1024);
const sessionFile = z.string().regex(/^[\w-]+\.jsonl$/);
const base64 = z.string().max(Math.ceil(maxAssetOperationBytes / 3) * 4).base64();
const sourceFields = {
  source: z.string().min(1).max(maxAssetOperationBytes).optional(),
  url: z.url().max(4096).optional(),
  force: z.boolean().optional(),
};
const sourceRequired = (value: { fileName?: string; source?: string; url?: string }) =>
  value.url ? value.source === undefined : value.fileName !== undefined && value.source !== undefined;

export const botModelConfigSchema = z.object({
  modelId: z.string().trim().min(1).max(1024),
  thinkingLevel: z.enum(thinkingLevels).optional(),
  contextWindow: z.number().int().positive().max(10485760).optional(),
  maxOutputTokens: z.number().int().positive().max(10485760).optional(),
});

export const appOperations: {
  name: string;
  description: string;
  method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
  path: string;
  readOnly: boolean;
  parameters: z.ZodType;
  refresh?: { type: "node" | "tool" | "skill"; nameField?: string };
}[] = [
  {
    name: "listNodes", description: "List installed nodes with metadata, descriptions and enabled state.", method: "GET", path: "/api/nodes/get", readOnly: true, parameters: z.strictObject({}),
  },
  {
    name: "setNodeEnabled", description: "Enable or disable an installed node.", method: "PUT", path: "/api/nodes/setEnabled", readOnly: false,
    parameters: z.strictObject({ name: pluginName, enabled: z.boolean() }), refresh: { type: "node", nameField: "name" },
  },
  {
    name: "installNode", description: "Install a node UMD from fileName/source, or download it from url; force explicitly allows overwriting. Download and version checks use the existing install endpoint.", method: "POST", path: "/api/nodes/install", readOnly: false,
    parameters: z.strictObject({ ...sourceFields, fileName: z.string().max(128).optional() }).refine(sourceRequired, "提供 url 或 fileName/source，不能同时提供 url 和 source"), refresh: { type: "node" },
  },
  {
    name: "uninstallNode", description: "Uninstall a node plugin. Workspace workbenches and node outputs are kept.", method: "DELETE", path: "/api/nodes/uninstall", readOnly: false,
    parameters: z.strictObject({ name: pluginName }), refresh: { type: "node", nameField: "name" },
  },
  {
    name: "listTools", description: "List tools in the plugin list with installed, enabled, description and config. Credentials are redacted in the output.", method: "GET", path: "/api/tools/get", readOnly: true, parameters: z.strictObject({}),
  },
  {
    name: "setToolEnabled", description: "Enable or disable a tool; enabling runs the tool's config validation.", method: "PUT", path: "/api/tools/setEnabled", readOnly: false,
    parameters: z.strictObject({ name: toolNameSchema, enabled: z.boolean() }), refresh: { type: "tool", nameField: "name" },
  },
  {
    name: "saveToolConfig", description: "Save a tool's complete config, validated against that tool's config rules. Never write back redaction placeholders.", method: "PUT", path: "/api/tools/save", readOnly: false,
    parameters: z.strictObject({ name: toolNameSchema, config: z.record(z.string(), z.json()) }), refresh: { type: "tool", nameField: "name" },
  },
  {
    name: "installTool", description: "Install a built-in optional tool from the plugin list by name, a .tool.js from fileName/source, or download from url; force explicitly allows overwriting.", method: "POST", path: "/api/tools/install", readOnly: false,
    parameters: z.strictObject({
      ...sourceFields,
      name: toolNameSchema.optional(),
      fileName: z.string().max(104).regex(/^[a-z][a-zA-Z0-9]*\.tool\.js$/).optional(),
    }).refine(
      value => value.name !== undefined
        ? value.url === undefined && value.fileName === undefined && value.source === undefined
        : sourceRequired(value),
      "提供内置可选工具 name、url 或 fileName/source，三者不能混用",
    ),
    refresh: { type: "tool" },
  },
  {
    name: "uninstallTool", description: "Uninstall a tool and delete its config.", method: "DELETE", path: "/api/tools/uninstall", readOnly: false,
    parameters: z.strictObject({ name: toolNameSchema }), refresh: { type: "tool", nameField: "name" },
  },
  {
    name: "listSkills", description: "List metadata of globally installed skills. For workspace skills use skillOperator.", method: "GET", path: "/api/skills/get", readOnly: true, parameters: z.strictObject({}),
  },
  {
    name: "listSkillFiles", description: "List the files and main file path of a global skill.", method: "GET", path: "/api/skills/list", readOnly: true, parameters: z.strictObject({ name: skillName }),
  },
  {
    name: "readSkillFile", description: "Read a UTF-8 file of a global skill; omit path to read the main SKILL.md.", method: "GET", path: "/api/skills/read", readOnly: true,
    parameters: z.strictObject({ name: skillName, path: skillPath.optional() }),
  },
  {
    name: "createSkillFile", description: "Create an empty file inside an installed skill without overwriting existing files. For a new skill use installSkill or skillOperator.", method: "POST", path: "/api/skills/create", readOnly: false,
    parameters: z.strictObject({ name: skillName, path: skillPath }), refresh: { type: "skill", nameField: "name" },
  },
  {
    name: "saveSkillFile", description: "Save an existing skill file. The main SKILL.md must keep the same frontmatter name and a valid description.", method: "PUT", path: "/api/skills/save", readOnly: false,
    parameters: z.strictObject({ name: skillName, path: skillPath.optional(), content: z.string().max(maxAssetOperationBytes) }), refresh: { type: "skill", nameField: "name" },
  },
  {
    name: "moveSkillFile", description: "Move or rename a file inside a skill without overwriting an existing target.", method: "PUT", path: "/api/skills/move", readOnly: false,
    parameters: z.strictObject({ name: skillName, path: skillPath, target: skillPath }), refresh: { type: "skill", nameField: "name" },
  },
  {
    name: "installSkill", description: "Install a skill file or archive from fileName/base64, or download from url; force explicitly allows overwriting.", method: "POST", path: "/api/skills/install", readOnly: false,
    parameters: z.strictObject({ fileName: z.string().max(128).optional(), base64: base64.min(1).optional(), url: z.url().max(4096).optional(), force: z.boolean().optional() })
      .refine(value => value.url ? value.base64 === undefined : value.fileName !== undefined && value.base64 !== undefined, "提供 url 或 fileName/base64，不能同时提供 url 和 base64"), refresh: { type: "skill" },
  },
  {
    name: "uninstallSkill", description: "Uninstall a global skill and its files. Workspace skills with the same name are unaffected.", method: "DELETE", path: "/api/skills/uninstall", readOnly: false,
    parameters: z.strictObject({ name: skillName }), refresh: { type: "skill", nameField: "name" },
  },
  {
    name: "listTeams", description: "List installed local teams and remote A2A teams with descriptions and enabled state.", method: "GET", path: "/api/agents/get", readOnly: true, parameters: z.strictObject({}),
  },
  {
    name: "readTeam", description: "Read a local team's member instructions and private resource files.", method: "GET", path: "/api/agents/read", readOnly: true,
    parameters: z.strictObject({ name: pluginName }),
  },
  {
    name: "setTeamEnabled", description: "Enable or disable a local team or remote A2A team.", method: "PUT", path: "/api/agents/setEnabled", readOnly: false,
    parameters: z.strictObject({ name: pluginName, enabled: z.boolean() }),
  },
  {
    name: "saveTeamFile", description: "Save an editable instruction, skill or knowledge file of a local team.", method: "PUT", path: "/api/agents/save", readOnly: false,
    parameters: z.strictObject({ name: pluginName, path: skillPath, content: z.string().max(maxAssetOperationBytes) }),
  },
  {
    name: "installTeam", description: "Install a team package from fileName/base64, or download from url; force explicitly allows overwriting.", method: "POST", path: "/api/agents/install", readOnly: false,
    parameters: z.strictObject({ fileName: z.string().max(128).optional(), base64: base64.min(1).optional(), url: z.url().max(4096).optional(), force: z.boolean().optional() })
      .refine(value => value.url ? value.base64 === undefined : value.fileName !== undefined && value.base64 !== undefined, "提供 url 或 fileName/base64，不能同时提供 url 和 base64"),
  },
  {
    name: "uninstallTeam", description: "Uninstall a local team or remove a remote A2A team connection.", method: "DELETE", path: "/api/agents/uninstall", readOnly: false,
    parameters: z.strictObject({ name: pluginName }),
  },
  {
    name: "connectRemoteTeam", description: "Connect a remote A2A team and register its AgentCard.", method: "POST", path: "/api/agents/connect", readOnly: false,
    parameters: z.strictObject({
      name: pluginName,
      cardUrl: z.url().max(4096).refine(value => {
        const url = new URL(value);
        return ["http:", "https:"].includes(url.protocol) && !url.username && !url.password && !url.hash;
      }, "请填写不含账号密码和锚点的 HTTP/HTTPS 地址"),
      token: z.string().max(8192).optional(),
    }),
  },
  {
    name: "listAssets", description: "List the file and folder tree of the global asset library (not the workspace assets directory).", method: "GET", path: "/api/assets/list", readOnly: true, parameters: z.strictObject({}),
  },
  {
    name: "createAssetDirectory", description: "Create a folder in the global asset library; path is relative to the library.", method: "POST", path: "/api/assets/mkdir", readOnly: false, parameters: z.strictObject({ path }),
  },
  {
    name: "renameAsset", description: "Move or rename a file or folder in the global asset library without overwriting an existing target.", method: "POST", path: "/api/assets/rename", readOnly: false, parameters: z.strictObject({ path, target: path }),
  },
  {
    name: "removeAsset", description: "Delete a file or empty folder from the global asset library. Never deletes recursively.", method: "DELETE", path: "/api/assets/remove", readOnly: false, parameters: z.strictObject({ path }),
  },
  {
    name: "readAsset", description: "Read a global asset file up to 20 MB; returns base64 and MIME type.", method: "GET", path: "/api/assets/read", readOnly: true, parameters: z.strictObject({ path }),
  },
  {
    name: "saveAsset", description: "Upload a file up to 20 MB as base64 to the global asset library. Never overwrites; the parent folder must exist.", method: "PUT", path: "/api/assets/save", readOnly: false, parameters: z.strictObject({ path, base64 }),
  },
  {
    name: "readDailyUsage",
    description: "Read text-model usage initiated from this machine on one day (local date YYYY-MM-DD): requests and tokens per vendor and model, with estimated usd from catalog prices (1 credit = 1 USD; excludes media generation; custom providers are unpriced and counted in unpricedTokens). Local owner only; shared devices and relay sessions get 403.",
    method: "GET", path: "/api/usage/daily", readOnly: true, parameters: z.strictObject({ date: z.string().regex(/^\d{4}-\d{2}-\d{2}$/) }),
  },
  {
    name: "listAgentSessions", description: "List built-in Agent conversations in the target workspace. directory is injected from the current workspace or target.directory.", method: "GET", path: "/api/agent/list", readOnly: true, parameters: z.strictObject({ directory }),
  },
  {
    name: "createAgentSession", description: "Create a new built-in Agent conversation in the target workspace without starting generation. directory is injected from the current workspace or target.directory.", method: "POST", path: "/api/agent/create", readOnly: false, parameters: z.strictObject({ directory }),
  },
  {
    name: "getAgentSession", description: "Read a built-in Agent conversation history; sessionFile comes from listAgentSessions. directory is injected from the current workspace or target.directory.", method: "GET", path: "/api/agent/get", readOnly: true, parameters: z.strictObject({ directory, sessionFile }),
  },
  {
    name: "renameAgentSession", description: "Rename a built-in Agent conversation. directory is injected from the current workspace or target.directory.", method: "PATCH", path: "/api/agent/rename", readOnly: false, parameters: z.strictObject({ directory, sessionFile, name: z.string().trim().min(1).max(80) }),
  },
  {
    name: "saveBotModel",
    description: "Immediately save a Coda card's model, thinking level, and context and output limits, shared by later direct chats and group handoffs; omitted optional fields reset to defaults. Returns a conflict while the card is replying; never starts generation.",
    method: "POST", path: "/api/bot/model/save", readOnly: false,
    parameters: botModelConfigSchema.extend({ file: sessionFile }).strict(),
  },
  {
    name: "saveBotPersona",
    description: "Set, import from a character card file (PNG/JSON/MD/TXT), or reset a Coda session's persona; optionally rename the session to match.",
    method: "POST",
    path: "/api/bot/persona/save",
    readOnly: false,
    parameters: z.strictObject({
      file: sessionFile,
      action: z.enum(["set", "import", "reset"]).optional(),
      path: z.string().trim().min(1).max(1024).optional(),
      persona: z.string().trim().min(1).max(20000).nullable().optional(),
      name: z.string().trim().min(1).max(40).optional(),
      renameToCard: z.boolean().optional(),
    }),
  },
  {
    name: "saveBotAvatar",
    description: "Set or reset a single Coda session's avatar: a built-in animated avatar, a local image path, or PNG/JPEG/WebP/GIF data in dataBase64. action reset restores the default avatar.",
    method: "POST",
    path: "/api/bot/avatar/save",
    readOnly: false,
    parameters: z.strictObject({
      file: sessionFile,
      action: z.enum(["set", "reset"]).optional(),
      avatar: z.enum(allBotAvatarIds).optional(),
      path: z.string().trim().min(1).max(1024).optional(),
      dataBase64: z.string().trim().min(1).max(Math.ceil((5 * 1024 * 1024) / 3) * 4 + 128).optional(),
    }),
  },
  {
    name: "saveBotWorkspace",
    description: "Bind or unbind a single Coda session's default folder workspace. directory null or empty string unbinds and restores the default ~/.coda/cd-<uuid>.",
    method: "POST",
    path: "/api/bot/workspace/save",
    readOnly: false,
    parameters: z.strictObject({
      file: sessionFile,
      directory: z.string().trim().max(4096).nullable().optional(),
    }),
  },
  {
    name: "addBotGroupMembers",
    description: "Add members to an existing Coda group chat. members lists the single Coda session files to add; a group holds at most 12 members.",
    method: "POST",
    path: "/api/bot/members/save",
    readOnly: false,
    parameters: z.strictObject({
      file: sessionFile,
      members: z.array(sessionFile).min(1).max(12),
    }),
  },
];

export function isReadOnlyAppOperation(name: string): boolean {
  return appOperations.find(item => item.name === name)?.readOnly === true;
}

export const listAppOperationsSchema = z.strictObject({ name: z.string().optional() });
export const appOperationSchema = z.strictObject({ name: z.string(), parameters: z.record(z.string(), z.json()).default({}) });

export function listAppOperationsResult(name?: string) {
  return appOperations.filter(item => !name || item.name === name).map(({ name: operationName, description, readOnly, parameters, path: operationPath }) => {
    const schema = z.toJSONSchema(parameters);
    if (operationPath.startsWith("/api/agent/")) {
      delete schema.properties?.directory;
      if (schema.required) schema.required = schema.required.filter(key => key !== "directory");
    }
    return { name: operationName, description, readOnly, parameters: schema };
  });
}
