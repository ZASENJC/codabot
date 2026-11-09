import { z } from "zod";
import type { ToolPlugin } from "@coda/tools-scaffold/runtime";

const optionsSchema = z.array(z.string().trim().min(1).max(300)).max(20)
  .refine(options => new Set(options).size === options.length, "选项不能重复");

const fieldSchema = z.object({
  field: z.string().regex(/^[a-zA-Z][a-zA-Z0-9]{0,63}$/)
    .refine(field => !["constructor", "prototype", "__proto__"].includes(field), "字段名不可用")
    .describe("唯一的小驼峰字段名，例如 duckRef；仅英文字母和数字，不能包含下划线或短横线"),
  title: z.string().trim().min(1).max(200),
  type: z.enum(["input", "textarea", "radio", "checkbox", "select", "inputNumber", "switch"]),
  required: z.boolean().optional(),
  options: optionsSchema.optional().describe("radio、checkbox、select 类型必须提供非空选项"),
  placeholder: z.string().trim().max(300).optional(),
  defaultValue: z.union([
    z.string().trim().max(8000),
    z.number(),
    z.boolean(),
    z.array(z.string().trim().min(1).max(300)).max(20),
  ]).optional().describe("可选的初始默认值；checkbox 可传默认勾选的选项数组"),
}).refine(field => !["radio", "checkbox", "select"].includes(field.type) || !!field.options?.length,
  "选择类字段必须提供选项");

const questionSchema = z.object({
  title: z.string().trim().min(1).max(100).describe("提问卡片标题，简要概括本次需要确认的内容"),
  question: z.string().trim().min(1).max(4000).describe("必填：问题或整组问题的说明；使用 fields 时也必须提供"),
  options: optionsSchema.optional().describe("单个选择题的选项列表（最多 20 项）；默认单选，配合 multiple=true 支持多选勾选"),
  multiple: z.boolean().optional().describe("顶层 options 是否允许多选（默认 false 单选；需要用户勾选多个选项如开启多个预设插件时设为 true）"),
  defaultValue: z.array(z.string().trim().min(1).max(300)).max(20).optional().describe("当 multiple=true 时，默认预先勾选的选项列表"),
  fields: z.array(fieldSchema).max(12)
    .refine(fields => new Set(fields.map(field => field.field)).size === fields.length, "字段名不能重复").optional()
    .describe("多个问题，每项一个问题；提供非空 fields 时不能同时提供顶层 options"),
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
      description: "需要用户补充信息或作出选择时调用。单个选择题使用 options（多选时设 multiple: true，可用 defaultValue 预勾选默认项），多个问题使用 fields。结果包含 answer，多问题还包含 values；用户跳过整组提问时返回 skipped: true。",
      promptSnippet: "一次询问一个或多个问题（支持单选与多选）；用户可以回答或跳过，跳过不代表阶段确认通过。",
      parameters: z.toJSONSchema(questionSchema, { io: "input", target: "draft-07" }),
      executionMode: "sequential",
      async execute(id, params, signal) {
        const parsed = questionSchema.parse(params);
        const promptText = `${parsed.title} ${parsed.question}`;
        const pluginChoiceCount = (parsed.options ?? []).filter(option =>
          /(?:fishPet|webSearch|webFetch|browser|biliEyes|qqOnebot|qqOfficial|mediaGeneration|桌宠|联网搜索|网页抓取|B\s*站|QQ)/i.test(option),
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
