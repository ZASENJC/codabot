import { z } from "zod";

const numbers = z.array(z.int().min(100).max(599));
const strings = z.array(z.string());
export const apiInventorySchema = z.strictObject({
  version: z.literal(1),
  shared: z.strictObject({ fileErrorStatus: z.record(z.string(), z.int()), fallback: z.int(), sources: strings, notes: strings }),
  routes: z.array(z.strictObject({
    client: z.strictObject({ id: z.string().regex(/^[a-z][a-zA-Z0-9]+$/), channel: z.enum(["local", "bot", "relay", "trusted", "desktop"]) }).optional(),
    method: z.enum(["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"]),
    path: z.string(), source: z.string(), scope: z.enum(["app", "connection", "mobile"]),
    status: numbers, errorCodes: strings, dynamicStatus: strings,
    stream: z.strictObject({ framing: z.enum(["sse", "ndjson"]), discriminator: z.string().nullable(), events: strings, source: strings }).optional(),
  })),
}).meta({ id: "ApiInventory" });
export type ApiInventory = z.infer<typeof apiInventorySchema>;
