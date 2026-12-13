import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { mkdtemp, rm, writeAtomic } from "@coda/file";
import { z } from "zod";
import { wireJsonSchema } from "../src/wire";
import { hostCallSchema, hostCancelSchema, hostReplySchema, hostEventSchema, hostOperations } from "../src/hostApi";
import { pluginManifestV2Schema } from "../src/pluginManifest";
import { kernelVersionSchema, kernelEventSchema, kernelCommands } from "../src/kernelEvent";
import { kernelJsonSchema, kernelRecordSchema, nonScalar } from "../src/kernelScalar";
import { sessionFileVersionSchema, sessionHeaderSchema, sessionEntrySchema } from "../src/sessionFile";
import { apiInventorySchema } from "../src/apiInventory";
import { exportClientApi } from "./exportClientApi";
import { clientSchemas } from "../src/clientPolicy";
import { exportSettingsSaveSchema } from "./settingsSchema";

const root = resolve(import.meta.dirname, "../../..");
const schemaPath = resolve(root, "packages/contracts/clientSchema.json");
const rustPath = resolve(root, "crates/codaContracts/src/generated.rs");
const shapes: Record<string, z.ZodType> = {
  hostEvent: hostEventSchema, hostCall: hostCallSchema, hostCancel: hostCancelSchema, hostReply: hostReplySchema, pluginManifestV2: pluginManifestV2Schema,
  kernelVersion: kernelVersionSchema, kernelEvent: kernelEventSchema, sessionHeader: sessionHeaderSchema, sessionEntry: sessionEntrySchema,
  apiInventory: apiInventorySchema, ...kernelCommands, ...clientSchemas,
};
for (const [name, op] of Object.entries(hostOperations)) {
  const stem = name.replace(/(?:^|\.)([a-z])/g, (_, c: string) => c.toUpperCase());
  shapes[`host${stem}Input`] = op.input;
  shapes[`host${stem}Output`] = op.output;
}
// The root is a namespace, not a message. Named properties are individually referenced schemas.
for (const [name, schema] of Object.entries(shapes)) {
  // Name the original instance, not a cloned root. Nested callers must reference the same
  // definition (otherwise typify names distinct `input` fields alike inside a tagged union).
  if (!schema.meta()?.id) z.globalRegistry.add(schema, { id: name[0]!.toUpperCase() + name.slice(1) });
}
const nested = { $ref: "#/definitions/KernelJson" };
const record = { propertyNames: { type: "string", not: nonScalar }, additionalProperties: nested };
const document = z.toJSONSchema(z.strictObject(shapes), {
  target: "draft-7",
  // Both transforms only snapshot the JSON domain described explicitly below.
  unrepresentable: ({ zodSchema }) => [kernelJsonSchema, kernelRecordSchema].some(schema => Object.is(schema, zodSchema)) ? "any" : "throw",
  override({ zodSchema, jsonSchema }) {
    if (Object.is(zodSchema, kernelRecordSchema)) Object.assign(jsonSchema, { type: "object", ...record });
    if (Object.is(zodSchema, kernelJsonSchema)) Object.assign(jsonSchema, {
      // JSON Schema applies each keyword only to its instance type. Rust String already enforces scalar values.
      not: { type: "string", ...nonScalar }, items: nested, ...record,
      "x-rust-type": { crate: "serde_json", version: "1", path: "serde_json::Value" },
    });
    // JSON Schema already describes JSON instances; {} is precisely the set accepted by z.json().
    if (zodSchema === wireJsonSchema) { for (const key of Object.keys(jsonSchema)) delete jsonSchema[key]; }
    if (typeof jsonSchema.const === "number" && Number.isInteger(jsonSchema.const)) jsonSchema.type = "integer";
    // typify enforces integer enums on deserialization, but represents a numeric const as plain i64.
    if (zodSchema === kernelVersionSchema || zodSchema === sessionFileVersionSchema) {
      jsonSchema.enum = [jsonSchema.const!];
      delete jsonSchema.const;
    }
  },
});
document.title = "ClientContracts";
// 设置保存的 input JSON Schema 不经 typify，先于其生成，单独写出。
await exportSettingsSaveSchema();
const temporary = await mkdtemp(resolve(tmpdir(), "codaContracts"));
try {
  // typify 0.10.1 cannot generate `not: {pattern}`. Only these Unicode checks are redundant
  // for Rust String (including object keys); keep all other constraints and the complete published schema.
  const input = resolve(temporary, "clientSchema.json");
  const forbidden = [JSON.stringify(nonScalar), JSON.stringify({ type: "string", ...nonScalar })];
  await writeAtomic(input, JSON.stringify(document, (key, value) =>
    key === "not" && forbidden.includes(JSON.stringify(value)) ? undefined : value));
  const generated = spawnSync("cargo", ["typify", "--no-builder", "--crate", "serde_json@*", input, "--output", "-"], {
    cwd: root, encoding: "utf8", maxBuffer: 64 * 1024 * 1024,
  });
  if (generated.status !== 0) throw new Error(generated.stderr || generated.error?.message || "cargo typify failed");
  // typify makes optional records Option<T>, which otherwise maps explicit JSON null to absence.
  const optionalMetadata = "metadata: ::std::option::Option<KernelRecord>,";
  if (!generated.stdout.includes(optionalMetadata)) throw new Error("Missing generated SessionEntry.metadata");
  const rust = generated.stdout.replaceAll(optionalMetadata, '#[serde(default, deserialize_with = "crate::metadata")]\n        ' + optionalMetadata);
  await exportClientApi(root);
  await writeAtomic(schemaPath, JSON.stringify(document, null, 2) + "\n");
  // The complete schema is checked in next to the TS; don't duplicate it in Rust doc comments.
  await writeAtomic(rustPath, "// Generated by exportContracts.ts; do not edit.\n" + rust.replace(/^\s*\/\/\/.*\n/gm, ""));
} finally {
  await rm(temporary, { recursive: true, force: true });
}
