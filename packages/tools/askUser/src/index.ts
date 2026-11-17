import { z } from "zod";
import type { ToolPlugin } from "@coda/tools-scaffold/runtime";

const optionsSchema = z.array(z.string().trim().min(1).max(300)).max(20)
  .refine(options => new Set(options).size === options.length, "选项不能重复");

const fieldSchema = z.object({
  field: z.string().regex(/^[a-zA-Z][a-zA-Z0-9]{0,63}$/)
    .refine(field => !["constructor", "prototype", "__proto__"].includes(field), "字段名不可用")
    .describe("Unique camelCase field name, e.g. duckRef; letters and digits only, no underscores or hyphens."),
  title: z.string().trim().min(1).max(200),
  type: z.enum(["input", "textarea", "radio", "checkbox", "select", "inputNumber", "switch"]),
  required: z.boolean().optional(),
  options: optionsSchema.optional().describe("Non-empty options; required for radio, checkbox and select."),
  placeholder: z.string().trim().max(300).optional(),
  defaultValue: z.union([
    z.string().trim().max(8000),
    z.number(),
    z.boolean(),
    z.array(z.string().trim().min(1).max(300)).max(20),
  ]).optional().describe("Optional initial value; for checkbox, an array of pre-checked options."),
}).refine(field => !["radio", "checkbox", "select"].includes(field.type) || !!field.options?.length,
  "选择类字段必须提供选项");

const questionSchema = z.object({
  title: z.string().trim().min(1).max(100).describe("Card title summarizing what needs confirmation."),
  question: z.string().trim().min(1).max(4000).describe("Required. The question, or an intro for the question set; required even with fields."),
  options: optionsSchema.optional().describe("Options for a single choice question (max 20). Single-select by default; set multiple=true for multi-select."),
  multiple: z.boolean().optional().describe("Allow multiple selections for top-level options. Default false; set true when the user should pick several, e.g. enabling multiple preset plugins."),
  defaultValue: z.array(z.string().trim().min(1).max(300)).max(20).optional().describe("Options pre-checked when multiple=true."),
  fields: z.array(fieldSchema).max(12)
    .refine(fields => new Set(fields.map(field => field.field)).size === fields.length, "字段名不能重复").optional()
    .describe("Multiple questions, one per item. Cannot be combined with top-level options."),
}).refine(
  request => !request.fields?.length || (request.options === undefined && request.multiple === undefined && request.defaultValue === undefined),
  "动态表单不能同时提供顶层选项配置",
);

const plugin: ToolPlugin = {
  validateConfig(config) {
    if (Object.keys(config).length) throw new Error("提问器工具没有配置项");
    return {};
  },
  createTools({ question }) {
    if (!question) return [];
    return [{
      name: "askUser",
      label: "提问器",
      description: "Ask the user for missing information or a choice. Use options for one choice question (multiple: true for multi-select, defaultValue to pre-check), or fields for several questions. Returns answer, plus values for multi-question forms; skipped: true if the user skipped the whole set.",
      promptSnippet: "Ask the user one or more questions (single or multi-select); a skip is not stage approval.",
      parameters: z.toJSONSchema(questionSchema, { io: "input", target: "draft-07" }),
      executionMode: "sequential",
      async execute(id, params, signal) {
        const parsed = questionSchema.parse(params);
        const promptText = `${parsed.title} ${parsed.question}`;
        const pluginChoiceCount = (parsed.options ?? []).filter(option =>
          /(?:fishPet|webSearch|webFetch|browser|biliEyes|qqOfficial|mediaGeneration|桌宠|联网搜索|网页抓取|B\s*站|QQ)/i.test(option),
        ).length;
        const shouldForceMultiple = parsed.multiple === undefined
          && (parsed.options?.length ?? 0) >= 2
          && (pluginChoiceCount >= 2 || /插件|装备|多选|勾选哪些/.test(promptText));
        const shouldPrecheckAll = shouldForceMultiple
          && parsed.defaultValue === undefined
          && pluginChoiceCount >= 2
          && /开启|启用|确认|保持|推荐/.test(promptText)
          && !/卸载|删除|移除|禁用|解绑/.test(promptText);
        const request = shouldForceMultiple
          ? { ...parsed, multiple: true, ...(shouldPrecheckAll ? { defaultValue: parsed.options } : {}) }
          : parsed;
        const result = await question.ask(id, request, signal);
        return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
      },
    }];
  },
};

export default plugin;
