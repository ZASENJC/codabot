import { Check, Errors } from "typebox/schema";

function record(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

// 模型有时把数值或布尔值写成字符串、把单个数组项直接返回，或给可选字段填 null。
// 只按字段声明转换；最后仍用完整 JSON Schema（包括组合与引用）校验后才执行。
function normalize(schema: unknown, value: unknown): unknown {
  if (!record(schema)) return value;
  switch (schema.type) {
    case "object": {
      if (!record(value) || !record(schema.properties)) return value;
      const required = Array.isArray(schema.required) ? schema.required : [];
      const entries: [string, unknown][] = [];
      for (const [key, item] of Object.entries(value)) {
        const field = Object.getOwnPropertyDescriptor(schema.properties, key)?.value;
        if (record(field) && typeof field.type === "string" && field.type !== "null" && item === null && !required.includes(key)) continue;
        entries.push([key, normalize(field, item)]);
      }
      return Object.fromEntries(entries);
    }
    case "array":
      return (Array.isArray(value) ? value : [value]).map((item, i) => normalize(
        Array.isArray(schema.prefixItems) && i < schema.prefixItems.length ? schema.prefixItems[i] : schema.items, item,
      ));
    case "integer":
    case "number": {
      if (typeof value !== "string" || !value.trim()) return value;
      const number = Number(value);
      return Number.isFinite(number) ? (schema.type === "integer" ? Math.trunc(number) : number) : value;
    }
    case "boolean":
      if (value === "true" || value === "1" || value === 1) return true;
      if (value === "false" || value === "0" || value === 0) return false;
      return value;
    case "string":
      return value === null || typeof value === "number" || typeof value === "boolean" ? String(value) : value;
    default:
      return value;
  }
}

export function parseNodeToolArguments(name: string, schema: Record<string, unknown>, input: unknown): Record<string, unknown> {
  if (!record(input)) throw new Error("工具参数必须是对象");
  if (Check(schema, input)) return structuredClone(input);
  const args = normalize(schema, input);
  const [valid, errors] = Errors(schema, args);
  if (!valid || !record(args)) throw new Error(`工具 ${name} 参数无效：${errors.map(error => `${error.instancePath} ${error.message}`).join("；")}`);
  return structuredClone(args);
}
