import { z } from "zod";
import type { ToolPlugin } from "@coda/tools-scaffold/runtime";

const configSchema = z.object({
  allowRead: z.boolean().default(true),
  allowCreate: z.boolean().default(true),
  allowUpdate: z.boolean().default(true),
}).strict();

const plugin: ToolPlugin = {
  validateConfig: config => configSchema.parse(config),
  createTools({ config, skills }) {
    if (!skills) return [];
    const { allowRead, allowCreate, allowUpdate } = configSchema.parse(config);
    const actions: ["list", ...("read" | "create" | "update")[]] = ["list"];
    if (allowRead) actions.push("read");
    if (allowCreate) actions.push("create");
    if (allowUpdate) actions.push("update");
    const requestSchema = z.object({
      action: z.enum(actions),
      name: z.string().trim().min(1).max(128).optional().describe("Skill name; required for read/create/update. Use camelCase for new skills."),
      scope: z.enum(["workspace", "global"]).optional().describe("workspace = current workspace skills, global = global skills. create defaults to workspace; other actions default to same-name precedence."),
      path: z.string().min(1).max(4096).optional().describe("File path relative to the skill directory, default SKILL.md; may point to a references file. No section anchors."),
      content: z.string().max(200000).optional().describe("Required for create/update: full file content. SKILL.md must have YAML frontmatter with name and description."),
    }).strict();
    return [{
      name: "skillOperator",
      label: "Skill 操作器",
      description: `Manage skills. Allowed actions: ${actions.join(", ")}. list returns the live skill catalog; use scope to see global versions shadowed by same-name workspace skills. read reads the body or reference files. create adds a skill or file without overwriting. update replaces an existing file with full content. name is required except for list; writes also need content. Create SKILL.md first for a new skill.`,
      promptSnippet: "Query the skill catalog; read and maintain skills and their reference files.",
      promptGuidelines: allowRead ? [
        "For every task, first check skill names and descriptions with skillOperator(action=list). If a skill matches, read its SKILL.md with action=read before doing real work. Use skills with disableModelInvocation=true only when the user names them. Do not force a skill onto casual chat or unmatched tasks.",
        "Read the references the current stage needs. Resolve relative links against the current document's directory, convert them to a path relative to the skill root, and drop section anchors. For cross-skill links, list first to confirm the target name and scope; do not assume global and workspace skills are siblings.",
        "A skill already fully read in this context and still applicable may be reused. Briefly state which skill you use and follow its stages and the user's request. A catalog entry or an old conversation summary does not count as reading the body; if a file is unreadable, say what is missing and never claim you read it.",
      ] : ["Skill body reading is disabled; list only returns the catalog and does not mean a skill was read or applied."],
      parameters: z.toJSONSchema(requestSchema, { io: "input", target: "draft-07" }),
      executionMode: "sequential",
      async execute(_id, params, signal) {
        const { action, name, scope, path, content } = requestSchema.parse(params);
        signal?.throwIfAborted();
        let result;
        if (action === "list") {
          result = { skills: skills.list(scope) };
        } else {
          if (!name) throw new Error("请提供技能名称 name");
          const location = { name, scope, path };
          if (action === "read") result = await skills.read(location, signal);
          else {
            if (content === undefined) throw new Error("请提供文件完整内容 content");
            result = await skills[action]({ ...location, content }, signal);
          }
        }
        return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
      },
    }];
  },
};

export default plugin;
