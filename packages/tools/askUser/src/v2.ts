import { call } from "@coda/host";
import type { ToolPluginV2 } from "@coda/tools-scaffold/runtime";

type JsonValue = string | number | boolean | null | JsonValue[] | { [key: string]: JsonValue };
type JsonObject = { [key: string]: JsonValue };

const fieldTypes = ["input", "textarea", "radio", "checkbox", "select", "inputNumber", "switch"] as const;
const choiceTypes = new Set<string>(["radio", "checkbox", "select"]);
const reservedFieldNames = new Set(["constructor", "prototype", "__proto__"]);

const optionsSchema: JsonObject = {
  type: "array",
  items: { type: "string", minLength: 1, maxLength: 300 },
  maxItems: 20,
};

const questionParameters: JsonObject = {
  type: "object",
  properties: {
    title: { type: "string", minLength: 1, maxLength: 100, description: "Card title summarizing what needs confirmation." },
    question: { type: "string", minLength: 1, maxLength: 4000, description: "Required. The question, or an intro for the question set; required even with fields." },
    options: { ...optionsSchema, description: "Options for a single choice question (max 20). Single-select by default; set multiple=true for multi-select." },
    multiple: { type: "boolean", description: "Allow multiple selections for top-level options. Default false; set true when the user should pick several, e.g. enabling multiple preset plugins." },
    defaultValue: { ...optionsSchema, description: "Options pre-checked when multiple=true." },
    fields: {
      type: "array",
      maxItems: 12,
      description: "Multiple questions, one per item. Cannot be combined with top-level options.",
      items: {
        type: "object",
        properties: {
          field: { type: "string", pattern: "^[a-zA-Z][a-zA-Z0-9]{0,63}$", description: "Unique camelCase field name, e.g. duckRef; letters and digits only, no underscores or hyphens." },
          title: { type: "string", minLength: 1, maxLength: 200 },
          type: { type: "string", enum: [...fieldTypes] },
          required: { type: "boolean" },
          options: { ...optionsSchema, description: "Non-empty options; required for radio, checkbox and select." },
          placeholder: { type: "string", maxLength: 300 },
          defaultValue: {
            anyOf: [
              { type: "string", maxLength: 8000 },
              { type: "number" },
              { type: "boolean" },
              optionsSchema,
            ],
            description: "Optional initial value; for checkbox, an array of pre-checked options.",
          },
        },
        required: ["field", "title", "type"],
        additionalProperties: false,
      },
    },
  },
  required: ["title", "question"],
  additionalProperties: false,
};

function parseOptions(value: unknown, label: string): string[] {
  if (!Array.isArray(value) || value.length > 20) throw new Error(`${label} 无效`);
  const list: string[] = [];
  const seen = new Set<string>();
  for (const item of value) {
    if (typeof item !== "string") throw new Error(`${label} 必须是字符串数组`);
    const trimmed = item.trim();
    if (!trimmed || trimmed.length > 300) throw new Error(`${label} 选项长度无效`);
    if (seen.has(trimmed)) throw new Error("选项不能重复");
    seen.add(trimmed);
    list.push(trimmed);
  }
  return list;
}

function parseField(raw: unknown): JsonObject {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) throw new Error("问题字段必须是对象");
  const item = raw as Record<string, unknown>;
  const allowed = new Set(["field", "title", "type", "required", "options", "placeholder", "defaultValue"]);
  for (const key of Object.keys(item)) {
    if (!allowed.has(key)) throw new Error(`字段包含未知属性 ${key}`);
  }
  if (typeof item.field !== "string" || !/^[a-zA-Z][a-zA-Z0-9]{0,63}$/.test(item.field) || reservedFieldNames.has(item.field)) {
    throw new Error("字段名不可用");
  }
  if (typeof item.title !== "string" || !item.title.trim() || item.title.trim().length > 200) throw new Error("字段标题无效");
  if (typeof item.type !== "string" || !fieldTypes.includes(item.type as (typeof fieldTypes)[number])) throw new Error("字段类型无效");
  const out: JsonObject = { field: item.field, title: item.title.trim(), type: item.type };
  if (item.required !== undefined) {
    if (typeof item.required !== "boolean") throw new Error("required 必须是布尔值");
    out.required = item.required;
  }
  if (item.options !== undefined) out.options = parseOptions(item.options, "字段选项");
  if (choiceTypes.has(item.type) && !(Array.isArray(out.options) && out.options.length > 0)) {
    throw new Error("选择类字段必须提供选项");
  }
  if (item.placeholder !== undefined) {
    if (typeof item.placeholder !== "string" || item.placeholder.trim().length > 300) throw new Error("placeholder 无效");
    out.placeholder = item.placeholder.trim();
  }
  if (item.defaultValue !== undefined) {
    const dv = item.defaultValue;
    if (typeof dv === "string") {
      if (dv.trim().length > 8000) throw new Error("defaultValue 过长");
      out.defaultValue = dv.trim();
    } else if (typeof dv === "number") {
      if (!Number.isFinite(dv)) throw new Error("defaultValue 无效");
      out.defaultValue = dv;
    } else if (typeof dv === "boolean") {
      out.defaultValue = dv;
    } else if (Array.isArray(dv)) {
      if (dv.length > 20) throw new Error("defaultValue 数组过长");
      out.defaultValue = dv.map(v => {
        if (typeof v !== "string" || !v.trim() || v.trim().length > 300) throw new Error("defaultValue 数组项无效");
        return v.trim();
      });
    } else {
      throw new Error("defaultValue 类型无效");
    }
  }
  return out;
}

function parseQuestionRequest(args: Record<string, unknown>): JsonObject {
  const allowed = new Set(["title", "question", "options", "multiple", "defaultValue", "fields"]);
  for (const key of Object.keys(args)) {
    if (!allowed.has(key)) throw new Error(`askUser 不接受字段 ${key}`);
  }
  if (typeof args.title !== "string" || !args.title.trim() || args.title.trim().length > 100) throw new Error("title 无效");
  if (typeof args.question !== "string" || !args.question.trim() || args.question.trim().length > 4000) throw new Error("question 无效");
  const parsed: JsonObject = { title: args.title.trim(), question: args.question.trim() };
  let options: string[] | undefined;
  if (args.options !== undefined) {
    options = parseOptions(args.options, "options");
    parsed.options = options;
  }
  if (args.multiple !== undefined) {
    if (typeof args.multiple !== "boolean") throw new Error("multiple 必须是布尔值");
    parsed.multiple = args.multiple;
  }
  if (args.defaultValue !== undefined) {
    if (!Array.isArray(args.defaultValue) || args.defaultValue.length > 20) throw new Error("defaultValue 无效");
    parsed.defaultValue = args.defaultValue.map(v => {
      if (typeof v !== "string" || !v.trim() || v.trim().length > 300) throw new Error("defaultValue 选项无效");
      return v.trim();
    });
  }
  if (args.fields !== undefined) {
    if (!Array.isArray(args.fields) || args.fields.length > 12) throw new Error("fields 无效");
    const fields = args.fields.map(parseField);
    const names = new Set(fields.map(f => f.field as string));
    if (names.size !== fields.length) throw new Error("字段名不能重复");
    if (fields.length && (args.options !== undefined || args.multiple !== undefined || args.defaultValue !== undefined)) {
      throw new Error("动态表单不能同时提供顶层选项配置");
    }
    parsed.fields = fields;
  }
  const promptText = `${parsed.title as string} ${parsed.question as string}`;
  const pluginChoiceCount = (options ?? []).filter(option =>
    /(?:fishPet|webSearch|webFetch|browser|biliEyes|qqOfficial|mediaGeneration|桌宠|联网搜索|网页抓取|B\s*站|QQ)/i.test(option),
  ).length;
  const shouldForceMultiple = parsed.multiple === undefined
    && (options?.length ?? 0) >= 2
    && (pluginChoiceCount >= 2 || /插件|装备|多选|勾选哪些/.test(promptText));
  const shouldPrecheckAll = shouldForceMultiple
    && parsed.defaultValue === undefined
    && pluginChoiceCount >= 2
    && /开启|启用|确认|保持|推荐/.test(promptText)
    && !/卸载|删除|移除|禁用|解绑/.test(promptText);
  if (shouldForceMultiple) {
    parsed.multiple = true;
    if (shouldPrecheckAll && options) parsed.defaultValue = options;
  }
  return parsed;
}

function validateConfig(config: Record<string, unknown>) {
  if (Object.keys(config).length) throw new Error("提问器工具没有配置项");
  return {};
}

const plugin: ToolPluginV2 = {
  validateConfig,
  createTools({ config }) {
    validateConfig(config);
    return [{
      name: "askUser",
      description: "Ask the user for missing information or a choice. Use options for one choice question (multiple: true for multi-select, defaultValue to pre-check), or fields for several questions. Returns answer, plus values for multi-question forms; skipped: true if the user skipped the whole set.",
      parameters: questionParameters,
      async execute(args, signal) {
        signal.throwIfAborted();
        const request = parseQuestionRequest(args);
        const result = await call("service", { service: "question", action: "ask", args: request }, signal);
        return { content: [{ type: "text", text: JSON.stringify(result) }], details: result };
      },
    }];
  },
};

export default plugin;
