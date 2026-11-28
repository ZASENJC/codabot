import { z } from "zod";
import type { wireJsonSchema } from "./wire.ts";

// An unpaired high, or a low without a preceding high. No whole-string regex stack for long text.
export const nonScalar = { pattern: String.raw`[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?:^|[^\uD800-\uDBFF])[\uDC00-\uDFFF]` };
const scalar = (text: string) => text.isWellFormed();
export const kernelKey = z.string().refine(scalar, "C3_INVALID_IDENTIFIER").meta({ not: nonScalar });
export const kernelId = kernelKey.min(1).max(1024);
export const kernelText = z.string().refine(scalar, "C3_INVALID_CONTENT").meta({ not: nonScalar });
// codaKernel/1.1 media references: workspace-relative, no control characters, drive letters or "..".
// Hosts still check the resolved path against the workspace root (symlinks included).
const workspaceRelative = (path: string) => path.trim().length > 0
  && !/[\x00-\x1f\x7f]/.test(path)
  && !/^(?:[\\/]|[a-zA-Z]:)/.test(path)
  && !path.split(/[\\/]/).includes("..");
export const kernelPath = kernelKey.min(1).max(4096).refine(workspaceRelative, "C3_INVALID_PATH");

/** Only the trusted producer of new prose may repair it. Never use when reading wire or history. */
export function prepareKernelWriteText(text: string): string {
  return text.toWellFormed();
}

type Json = z.infer<typeof wireJsonSchema>;
type RecordValue = Record<string, Json>;
function snapshot(input: unknown, ctx: z.RefinementCtx): Json {
  const fail = (message: string): never => { ctx.addIssue({ code: "custom", message }); return z.NEVER; };
  const active = new WeakSet<object>();
  const copies = new WeakMap<object, Json>();
  const root: RecordValue = {};
  const stack: ({ value: unknown; target: object; key: string | number } | { leave: object })[] = [{ value: input, target: root, key: "value" }];
  while (stack.length) {
    const item = stack.pop()!;
    if ("leave" in item) { active.delete(item.leave); continue; }
    const { value, target, key } = item;
    let copy: Json;
    if (typeof value === "string") {
      if (!value.isWellFormed()) return fail("C3_INVALID_CONTENT");
      copy = value;
    } else if (value === null || typeof value === "boolean" || typeof value === "number" && Number.isFinite(value)) {
      copy = value;
    } else {
      if (typeof value !== "object") return fail("C3_INVALID_JSON");
      if (active.has(value)) return fail("C3_INVALID_JSON");
      const prior = copies.get(value);
      if (prior !== undefined) copy = prior;
      else {
        const array = Array.isArray(value);
        if (!array && Object.getPrototypeOf(value) !== null && Object.getPrototypeOf(value) !== Object.prototype) return fail("C3_INVALID_JSON");
        copy = array ? [] : {};
        copies.set(value, copy);
        active.add(value);
        stack.push({ leave: value });
        const keys = array ? undefined : Object.keys(value);
        for (let i = (array ? value.length : keys!.length) - 1; i >= 0; i--) {
          const childKey = keys ? keys[i]! : i;
          if (typeof childKey === "string" && !childKey.isWellFormed()) return fail("C3_INVALID_IDENTIFIER");
          const data = Object.getOwnPropertyDescriptor(value, childKey);
          if (!data || !("value" in data)) return fail("C3_INVALID_JSON");
          stack.push({ value: data.value, target: copy, key: childKey });
        }
      }
    }
    // Define data properties (even "__proto__"); never carry a source getter/prototype/toJSON into the result.
    Object.defineProperty(target, key, { value: copy, enumerable: true, writable: true, configurable: true });
  }
  return root.value!;
}

export const kernelJsonSchema = z.transform(snapshot).register(z.globalRegistry, { id: "KernelJson" });
export const kernelRecordSchema = z.transform((input: unknown, ctx): RecordValue => {
  if (input === null || typeof input !== "object" || Array.isArray(input)) {
    ctx.addIssue({ code: "custom", message: "C3_INVALID_JSON" });
    return z.NEVER;
  }
  return snapshot(input, ctx) as RecordValue;
}).register(z.globalRegistry, { id: "KernelRecord" });

// Zod issues may contain untrusted keys. Only return fixed codes across C3 diagnostic boundaries.
function unicodeIssue(issues: readonly z.core.$ZodIssue[], input: unknown): string | undefined {
  for (const issue of issues) {
    if (issue.code === "custom" && (issue.message === "C3_INVALID_CONTENT" || issue.message === "C3_INVALID_IDENTIFIER")) return issue.message;
    if (issue.code === "unrecognized_keys" && issue.keys.some(key => !key.isWellFormed())) return "C3_INVALID_IDENTIFIER";
    let at = input;
    for (const key of issue.path) at = at !== null && typeof at === "object" ? Object.getOwnPropertyDescriptor(at, key)?.value : undefined;
    if (typeof at === "string" && !at.isWellFormed()) return "C3_INVALID_IDENTIFIER";
    if (issue.code === "invalid_union") {
      for (const branch of issue.errors) {
        const code = unicodeIssue(branch, at);
        if (code) return code;
      }
    }
  }
}

/** Strict public parser for wire/history and for final validation of a prepared live result. */
export function parseKernelInput<S extends z.ZodType>(schema: S, input: unknown): z.output<S> {
  let code: string;
  try {
    const result = schema.safeParse(input);
    if (result.success) return result.data;
    const issues = result.error.issues;
    const first = issues[0]!;
    code = unicodeIssue(issues, input) ?? (first.message === "C3_INVALID_JSON" ? first.message : first.code);
  } catch {
    // Native tool objects, unlike parsed JSON, may throw when accessed.
    code = "C3_INVALID_JSON";
  }
  throw new Error(code);
}
