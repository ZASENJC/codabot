import { call } from "@coda/host";
import type { ToolPluginV2 } from "@coda/tools-scaffold/runtime";

type SkillAction = "list" | "read" | "create" | "update";

function validateConfig(config: Record<string, unknown>) {
  const allowedKeys = new Set(["allowRead", "allowCreate", "allowUpdate"]);
  for (const key of Object.keys(config)) {
    if (!allowedKeys.has(key)) throw new Error("Skill 操作器配置包含未知字段");
  }
  const allowRead = config.allowRead ?? true;
  const allowCreate = config.allowCreate ?? true;
  const allowUpdate = config.allowUpdate ?? true;
  if (typeof allowRead !== "boolean" || typeof allowCreate !== "boolean" || typeof allowUpdate !== "boolean") {
    throw new Error("Skill 操作器配置项必须是布尔值");
  }
  return { allowRead, allowCreate, allowUpdate };
}

const plugin: ToolPluginV2 = {
  validateConfig,
  createTools({ config }) {
    const { allowRead, allowCreate, allowUpdate } = validateConfig(config);
    const actions: SkillAction[] = ["list"];
    if (allowRead) actions.push("read");
    if (allowCreate) actions.push("create");
    if (allowUpdate) actions.push("update");
    const allowedArgs = new Set(["action", "name", "scope", "path", "content"]);
    return [{
      name: "skillOperator",
      description: `Manage skills. Allowed actions: ${actions.join(", ")}. list returns the live skill catalog; use scope to see global versions shadowed by same-name workspace skills. read reads the body or reference files. create adds a skill or file without overwriting. update replaces an existing file with full content. name is required except for list; writes also need content. Create SKILL.md first for a new skill.`,
      parameters: {
        type: "object",
        properties: {
          action: { type: "string", enum: actions },
          name: { type: "string", minLength: 1, maxLength: 128, description: "Skill name; required for read/create/update. Use camelCase for new skills." },
          scope: { type: "string", enum: ["workspace", "global"], description: "workspace = current workspace skills, global = global skills. create defaults to workspace; other actions default to same-name precedence." },
          path: { type: "string", minLength: 1, maxLength: 4096, description: "File path relative to the skill directory, default SKILL.md; may point to a references file. No section anchors." },
          content: { type: "string", maxLength: 200000, description: "Required for create/update: full file content. SKILL.md must have YAML frontmatter with name and description." },
        },
        required: ["action"],
        additionalProperties: false,
      },
      async execute(args, signal) {
        signal.throwIfAborted();
        for (const key of Object.keys(args)) {
          if (!allowedArgs.has(key)) throw new Error(`skillOperator 不接受字段 ${key}`);
        }
        const action = args.action;
        if (typeof action !== "string" || !actions.includes(action as SkillAction)) throw new Error("不允许执行该技能操作");
        const scope = args.scope;
        if (scope !== undefined && scope !== "workspace" && scope !== "global") throw new Error("技能 scope 无效");
        const payload: Record<string, string> = {};
        if (scope !== undefined) payload.scope = scope;
        if (action !== "list") {
          if (typeof args.name !== "string" || !args.name.trim() || args.name.trim().length > 128) throw new Error("请提供技能名称 name");
          payload.name = args.name.trim();
          if (args.path !== undefined) {
            if (typeof args.path !== "string" || !args.path.length || args.path.length > 4096) throw new Error("技能文件路径 path 无效");
            payload.path = args.path;
          }
          if (action === "create" || action === "update") {
            if (typeof args.content !== "string" || args.content.length > 200000) throw new Error("请提供文件完整内容 content");
            payload.content = args.content;
          }
        }
        const result = await call("service", { service: "skills", action, args: payload }, signal);
        return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
      },
    }];
  },
};

export default plugin;
