// ACP 表单提问（`elicitation/create` 的 `requestedSchema`）解析成提问卡上的问题，并把作答拼回 `content`。
// `agy` 的 ask_question：每题一个属性 `qN`（单选为 `oneOf: [{ const, title }]`，多选为 `type: array` + `items.anyOf`），
// 旁边配一个可选的自由回答 `qN_other`；推荐项的标题以「(Recommended)」开头。其他 ACP 内核按规范的扁平表单显示。

export type ElicitChoice = { value: string | number; label: string; recommended: boolean };

export type ElicitField = {
  key: string;
  title: string;
  description: string;
  kind: "single" | "multi" | "text" | "number" | "integer" | "boolean";
  choices: ElicitChoice[];
  required: boolean;
  /** 与本题配对的自由回答字段（`agy` 的 `<key>_other`），显示成选项下方的输入框。 */
  otherKey?: string;
  minItems?: number;
  maxItems?: number;
  minLength?: number;
  maxLength?: number;
  minimum?: number;
  maximum?: number;
};

/** 每个字段的作答：单选为选中的值，多选为值数组，文字与数字为输入的文本，布尔为开关。 */
export type ElicitValues = Record<string, unknown>;

type SchemaRecord = Record<string, unknown>;

const recommendedPrefix = /^\s*[(（]\s*(?:recommended|推荐)\s*[)）]\s*/iu;

function isRecord(value: unknown): value is SchemaRecord {
  return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}

function text(value: unknown): string {
  return typeof value === "string" ? value.trim() : "";
}

function count(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}

function choice(value: string | number, title: unknown): ElicitChoice {
  const raw = text(title) || String(value);
  const recommended = recommendedPrefix.test(raw);
  return { value, label: (recommended && raw.replace(recommendedPrefix, "")) || raw, recommended };
}

/** 选项：`oneOf` / `anyOf` 的 `{ const, title }`，或 `enum`（可带旧式 `enumNames`）。 */
function choicesOf(schema: SchemaRecord): ElicitChoice[] {
  const titled = schema.oneOf ?? schema.anyOf;
  if (Array.isArray(titled)) {
    return titled.flatMap(item =>
      isRecord(item) && (typeof item.const === "string" || typeof item.const === "number") ? [choice(item.const, item.title)] : [],
    );
  }
  if (Array.isArray(schema.enum)) {
    const names = Array.isArray(schema.enumNames) ? schema.enumNames : [];
    return schema.enum.flatMap((value, index) =>
      typeof value === "string" || typeof value === "number" ? [choice(value, names[index])] : [],
    );
  }
  return [];
}

function fieldOf(key: string, schema: SchemaRecord, required: boolean): ElicitField | undefined {
  const base = { key, title: text(schema.title) || key, description: text(schema.description), required, choices: [] as ElicitChoice[] };
  if (schema.type === "array") {
    const choices = isRecord(schema.items) ? choicesOf(schema.items) : [];
    if (!choices.length) return;
    return { ...base, kind: "multi", choices, minItems: count(schema.minItems), maxItems: count(schema.maxItems) };
  }
  const choices = choicesOf(schema);
  if (choices.length) return { ...base, kind: "single", choices };
  if (schema.type === "boolean") return { ...base, kind: "boolean" };
  if (schema.type === "number" || schema.type === "integer") {
    return { ...base, kind: schema.type, minimum: count(schema.minimum), maximum: count(schema.maximum) };
  }
  if (schema.type === "string") return { ...base, kind: "text", minLength: count(schema.minLength), maxLength: count(schema.maxLength) };
  return;
}

/** 解析出的问题；不是扁平对象表单或里面没有能显示的字段时为空，由调用方退回「只能跳过」。 */
export function parseElicitForm(schema: unknown): ElicitField[] {
  if (!isRecord(schema) || !isRecord(schema.properties)) return [];
  const properties = schema.properties;
  const required = new Set(Array.isArray(schema.required) ? schema.required.filter(item => typeof item === "string") : []);
  // 后端 JSON 不保证属性顺序：按键名自然排序（q1、q2 … q10）。
  const keys = Object.keys(properties).sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
  const fields: ElicitField[] = [];
  const paired = new Set<string>();
  for (const key of keys) {
    const schemaOf = properties[key];
    if (!isRecord(schemaOf)) continue;
    const field = fieldOf(key, schemaOf, required.has(key));
    if (!field) continue;
    const otherKey = `${key}_other`;
    const other = properties[otherKey];
    if ((field.kind === "single" || field.kind === "multi") && isRecord(other) && other.type === "string" && !choicesOf(other).length) {
      field.otherKey = otherKey;
      paired.add(otherKey);
    }
    fields.push(field);
  }
  return fields.filter(field => !paired.has(field.key));
}

/** 初始作答：用表单给的默认值，单选默认值须在选项里。 */
export function initialElicitValues(fields: readonly ElicitField[], schema: unknown): ElicitValues {
  const properties = isRecord(schema) && isRecord(schema.properties) ? schema.properties : {};
  const values: ElicitValues = {};
  for (const field of fields) {
    const fallback = isRecord(properties[field.key]) ? (properties[field.key] as SchemaRecord).default : undefined;
    const allowed = new Set<unknown>(field.choices.map(item => item.value));
    if (field.kind === "single") values[field.key] = allowed.has(fallback) ? fallback : undefined;
    else if (field.kind === "multi") values[field.key] = Array.isArray(fallback) ? fallback.filter(item => allowed.has(item)) : [];
    else if (field.kind === "boolean") values[field.key] = fallback === true;
    else values[field.key] = typeof fallback === "string" || typeof fallback === "number" ? String(fallback) : "";
    if (field.otherKey) values[field.otherKey] = "";
  }
  return values;
}

function numberOf(field: ElicitField, raw: string): number | undefined {
  const value = Number(raw);
  if (!raw || !Number.isFinite(value) || (field.kind === "integer" && !Number.isInteger(value))) return;
  if ((field.minimum !== undefined && value < field.minimum) || (field.maximum !== undefined && value > field.maximum)) return;
  return value;
}

/** 这一题作答是否有效（未作答的必答题、超出限制的输入都算无效），以及是否答了。 */
function fieldState(field: ElicitField, values: ElicitValues): { valid: boolean; answered: boolean } {
  const other = field.otherKey ? text(values[field.otherKey]) : "";
  const raw = values[field.key];
  switch (field.kind) {
    case "single": {
      const own = raw !== undefined;
      return { valid: own || !field.required, answered: own || Boolean(other) };
    }
    case "multi": {
      const picked = Array.isArray(raw) ? raw.length : 0;
      const inRange = (!picked && !field.required) || (picked >= (field.minItems ?? (field.required ? 1 : 0)) && picked <= (field.maxItems ?? Infinity));
      return { valid: inRange, answered: picked > 0 || Boolean(other) };
    }
    case "boolean":
      return { valid: true, answered: true };
    case "number":
    case "integer": {
      const input = text(raw);
      return { valid: input ? numberOf(field, input) !== undefined : !field.required, answered: Boolean(input) };
    }
    default: {
      const input = text(raw);
      const length = [...input].length;
      const valid = input
        ? length >= (field.minLength ?? 0) && length <= (field.maxLength ?? Infinity)
        : !field.required;
      return { valid, answered: Boolean(input) };
    }
  }
}

/** 能否提交：每题有效，且至少答了一题（只有开关的表单也算答了）。 */
export function canSubmitElicit(fields: readonly ElicitField[], values: ElicitValues): boolean {
  const states = fields.map(field => fieldState(field, values));
  return states.length > 0 && states.every(state => state.valid) && states.some(state => state.answered);
}

/**
 * 回给内核的 `content`：键与值都用表单自己的（单选回 `const`，多选回 `const` 数组）。没选的单选、多选不写；
 * 空着的可选文字字段写空串（`agy` 实测接受 `{"q1":"3","q1_other":""}`），有最短长度要求的则不写。
 */
export function buildElicitContent(fields: readonly ElicitField[], values: ElicitValues): Record<string, unknown> {
  const content: Record<string, unknown> = {};
  const putText = (key: string, minLength?: number) => {
    const input = text(values[key]);
    if (input || !minLength) content[key] = input;
  };
  for (const field of fields) {
    const raw = values[field.key];
    if (field.kind === "single") {
      if (raw !== undefined) content[field.key] = raw;
    } else if (field.kind === "multi") {
      const picked = new Set(Array.isArray(raw) ? raw : []);
      const ordered = field.choices.filter(item => picked.has(item.value)).map(item => item.value);
      if (ordered.length) content[field.key] = ordered;
    } else if (field.kind === "boolean") {
      content[field.key] = raw === true;
    } else if (field.kind === "number" || field.kind === "integer") {
      const value = numberOf(field, text(raw));
      if (value !== undefined) content[field.key] = value;
    } else {
      putText(field.key, field.minLength);
    }
    if (field.otherKey) putText(field.otherKey);
  }
  return content;
}
