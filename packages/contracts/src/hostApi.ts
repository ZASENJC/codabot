import { z } from "zod";
import { wireJsonSchema } from "./wire.ts";

// C1 is a data boundary. No path, credential, socket, database or process handle crosses it.
const obj = z.strictObject;
const id = z.string().min(1).max(256).meta({ id: "HostId" });
const json = wireJsonSchema;
const fields = z.record(z.string(), json);
const strings = z.record(z.string(), z.string());
const root = z.enum(["workspace", "bot", "shared", "assets", "skills", "pluginData", "temporary"]).meta({ id: "FileRoot" });
const path = obj({ root, relative: z.string().max(4096).regex(/^(?!\/)(?!.*[\\:\x00])(?!.*(?:^|\/)\.\.(?:\/|$)).*$/) }).meta({ id: "ScopedPath" });
const bytes = z.base64().meta({ id: "WireBytes" });
const fsEntry = obj({ name: z.string(), kind: z.enum(["file", "directory", "symlink"]), size: z.int().nonnegative(), modifiedMs: z.number() }).meta({ id: "FileEntry" });
const httpMethod = z.enum(["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"]).meta({ id: "HttpMethod" });
const origin = z.string().regex(/^https:\/\/[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?(?::[1-9][0-9]{0,4})?$/)
  .refine(value => URL.canParse(value) && new URL(value).origin === value).meta({ id: "HttpsOrigin" });
const routePath = z.string().regex(/^\/(?:[a-zA-Z0-9_-]+\/)*[a-zA-Z0-9_-]*$/);
const route = obj({ method: httpMethod, path: routePath });
const service = z.enum(["assets", "skills", "canvas", "question", "media", "pluginBuilder", "modelCatalog", "mailboxDelivery", "companionWindow", "search"]);
const program = z.enum(["dsh"]);
const browserAction = z.enum(["open", "navigate", "snapshot", "read", "click", "hover", "type", "pressKey", "scroll", "screenshot", "tabs", "newTab", "selectTab", "closeTab", "close"]);
const fsAccess = z.enum(["read", "write", "remove"]);
const routeMode = z.enum(["app", "loopback", "oauthCallback", "mcp"]);

export const hostCapabilitiesSchema = obj({
  fs: z.array(obj({ root, access: z.array(fsAccess).min(1) })).optional(),
  network: obj({
    origins: z.array(origin), requestOrigin: z.boolean().optional(), websocket: z.boolean().optional(),
    credentials: z.array(z.enum(["gateway", "pluginAccount"])).optional(),
  }).optional(),
  lease: z.boolean().optional(), kv: z.boolean().optional(), sqlite: z.boolean().optional(),
  ffmpeg: z.boolean().optional(), asr: z.boolean().optional(), process: z.array(program).optional(),
  browser: z.array(browserAction).optional(), routes: z.array(routeMode).optional(),
  services: z.array(service).optional(), log: z.boolean().optional(), events: z.boolean().optional(),
  secretStore: z.boolean().optional(), random: z.boolean().optional(),
}).meta({ id: "HostCapabilities" });

const httpHead = { status: z.int().min(100).max(599), headers: strings };
const httpResult = obj({ ...httpHead, body: bytes }).meta({ id: "HttpResponse" });
const routeRequest = obj({ registration: id, requestId: id, method: httpMethod, path: z.string(), query: strings, headers: strings, body: bytes });
const socketFrame = z.discriminatedUnion("kind", [
  obj({ kind: z.literal("text"), text: z.string() }), obj({ kind: z.literal("binary"), data: bytes }),
]).meta({ id: "SocketFrame" });
export const hostEventSchema = z.discriminatedUnion("type", [
  obj({ type: z.literal("routeRequest"), request: routeRequest }),
  obj({ type: z.literal("routeClosed"), requestId: id }),
  obj({ type: z.literal("socketMessage"), socket: id, frame: socketFrame }),
  obj({ type: z.literal("socketClosed"), socket: id, code: z.int() }),
  obj({ type: z.literal("event"), topic: id, payload: json }),
]).meta({ id: "HostEvent" });

const ok = z.null();
const expires = obj({ expiresAt: z.int() });
const credential = z.discriminatedUnion("kind", [
  obj({ kind: z.literal("gateway") }), obj({ kind: z.literal("pluginAccount"), handle: id }),
]);
function publicUrl(scheme: "https" | "wss") {
  return z.string().max(8192).regex(new RegExp(`^${scheme}://`)).refine(value => {
    if (!URL.canParse(value)) return false;
    const url = new URL(value);
    return url.protocol === `${scheme}:` && !url.username && !url.password && !url.hash;
  });
}
const httpRequest = obj({ url: publicUrl("https"), method: httpMethod, headers: strings.optional(), body: bytes.optional(), credential: credential.optional() }).meta({ id: "HttpRequest" });
const sqlValue = z.union([z.string(), z.number(), z.null(), obj({ base64: bytes })]);
const statement = obj({ sql: z.string(), bindings: z.array(sqlValue) });
function op<I extends z.ZodType, O extends z.ZodType>(input: I, output: O) { return { input, output }; }
export const hostOperations = {
  "fs.read": op(obj({ path }), bytes),
  "fs.stat": op(obj({ path }), fsEntry), "fs.list": op(obj({ path }), z.array(fsEntry)),
  "fs.glob": op(obj({ path, pattern: z.string(), limit: z.int().positive() }), z.array(path)),
  "fs.write": op(obj({ path, body: bytes, mode: z.enum(["atomic", "exclusive", "append"]) }), ok),
  "fs.mkdir": op(obj({ path, recursive: z.boolean() }), ok),
  "fs.move": op(obj({ path, target: path, exclusive: z.boolean() }), ok),
  "fs.copy": op(obj({ path, target: path, exclusive: z.boolean() }), ok),
  "fs.remove": op(obj({ path, recursive: z.boolean() }), ok),
  fetch: op(httpRequest, httpResult),
  "fetch.stream": op(httpRequest, obj({ ...httpHead, stream: id })),
  "fetch.read": op(obj({ stream: id }), obj({ data: bytes, end: z.boolean() })),
  "fetch.close": op(obj({ stream: id }), ok),
  "socket.open": op(obj({ url: publicUrl("wss"), credential: credential.optional() }), id),
  "socket.send": op(obj({ socket: id, frame: socketFrame }), ok), "socket.close": op(obj({ socket: id }), ok),
  "socket.authenticate": op(obj({ socket: id, accountHandle: id, exchange: z.enum(["identify", "resume"]), parameters: fields }), ok),
  "lease.claim": op(obj({}), expires), "lease.renew": op(obj({}), expires), "lease.release": op(obj({}), ok),
  "kv.get": op(obj({ key: id }), z.discriminatedUnion("state", [
    obj({ state: z.literal("missing") }), obj({ state: z.literal("found"), value: json }),
  ])),
  "kv.set": op(obj({ key: id, value: json }), ok), "kv.remove": op(obj({ key: id }), ok),
  "sqlite.transaction": op(obj({ statements: z.array(statement).min(1) }), z.array(z.array(z.record(z.string(), sqlValue)))),
  ffmpeg: op(obj({ operation: z.enum(["run", "probe"]), inputs: z.array(path), outputs: z.array(path), options: fields }), json),
  asr: op(obj({ input: path, lang: z.string().optional() }), obj({ text: z.string() })),
  process: op(obj({ program, args: z.array(z.string()) }), obj({ exitCode: z.int(), stdout: z.string(), stderr: z.string() })),
  browser: op(obj({ action: browserAction, session: id.optional(), args: fields }), json),
  "routes.register": op(obj({ mode: routeMode, routes: z.array(route).min(1) }), obj({ registration: id, baseUrl: z.string() })),
  "routes.reply": op(obj({ requestId: id, response: httpResult, stream: z.boolean().optional() }), ok),
  "routes.chunk": op(obj({ requestId: id, data: bytes, end: z.boolean() }), ok),
  "routes.remove": op(obj({ registration: id }), ok),
  "secretStore.bind": op(obj({ account: id, origin, secret: z.string().min(1) }), id),
  "secretStore.remove": op(obj({ handle: id }), ok),
  random: op(obj({ length: z.int().min(1).max(65536) }), bytes),
  service: op(obj({ service, action: id, args: fields }), json),
  log: op(obj({ level: z.enum(["debug", "info", "warn", "error"]), message: z.string(), fields: fields.optional() }), ok),
  "events.publish": op(obj({ topic: id, payload: json }), ok),
};

export type HostMethod = keyof typeof hostOperations;
export type HostInput<M extends HostMethod> = z.infer<(typeof hostOperations)[M]["input"]>;
export type HostOutput<M extends HostMethod> = z.infer<(typeof hostOperations)[M]["output"]>;
export type HostCapabilities = z.infer<typeof hostCapabilitiesSchema>;
export type HostEvent = z.infer<typeof hostEventSchema>;
export const hostFailureSchema = obj({ code: id, message: z.string(), status: z.int().min(400).max(599) }).meta({ id: "HostFailure" });
const frame = { version: z.literal(1), id };
const callVariants = Object.entries(hostOperations).map(([method, operation]) =>
  obj({ ...frame, method: z.literal(method), input: operation.input }),
);
export const hostCallSchema = z.discriminatedUnion("method", [callVariants[0]!, ...callVariants.slice(1)]).meta({ id: "HostCall" });
export const hostReplySchema = z.discriminatedUnion("state", [
  obj({ ...frame, state: z.literal("ok"), output: json }),
  obj({ ...frame, state: z.literal("error"), error: hostFailureSchema }),
]).meta({ id: "HostReply" });
export const hostCancelSchema = obj(frame).meta({ id: "HostCancel" });
