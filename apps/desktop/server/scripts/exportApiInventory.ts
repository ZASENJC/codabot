import { relative, resolve, sep } from "node:path";
import { existsSync, readFile, writeAtomic } from "@coda/file";
import { API, type Project } from "typescript/unstable/async";
import { isCallExpression, isConditionalExpression, isNumericLiteral, isPropertyAssignment, isVariableDeclaration, type Node } from "typescript/unstable/ast";
import { apiInventorySchema, type ApiInventory } from "@coda/contracts/apiInventory";

const root = resolve(import.meta.dirname, "../../../..");
const server = "apps/desktop/server/src/";
const mobile = "apps/desktop/mobile/src/server.ts";
const load = (file: string) => readFile(resolve(root, file), "utf8");
const api = new API();
const methods = "get|head|post|put|patch|delete|options";
type Route = ApiInventory["routes"][number];
type Mount = Pick<Route, "method" | "path" | "source" | "scope"> & { handlers: Node[]; project: Project };
const matches = (source: string, re: RegExp) => Array.from(source.matchAll(re), match => match[1]!);
const sorted = (items: Iterable<string>) => [...new Set(items)].sort();
function walk(node: Node, visit: (n: Node) => void) {
  visit(node);
  node.forEachChild(child => { walk(child, visit); });
}
async function mounts(project: Project, mobileProject: Project) {
  const result: Mount[] = [];
  const source = await load(server + "router.ts");
  const imports = new Map([...source.matchAll(/import (route\d+) from "\.\/(routes\/[^"]+)";/g)].map(m => [m[1], m[2]]));
  const mounted = [...source.matchAll(/app\.use\("(\/api\/[^"]*)", (route\d+)\)/g)];
  if (!mounted.length || mounted.length !== imports.size) throw new Error("無法辨識路由註冊表");
  function add(project: Project, scope: Route["scope"], source: string, path: string, method: string, ...handlers: Node[]) {
    result.push({ project, scope, source, path, method: method.toUpperCase() as Route["method"], handlers });
  }
  for (const [, path, route] of mounted) {
    const base = server + imports.get(route);
    const file = existsSync(resolve(root, base + ".ts")) ? base + ".ts" : base + "/index.ts";
    const ast = (await project.program.getSourceFile(resolve(root, file)))!;
    const registration = matches(ast.text, new RegExp(`\\.(${methods})\\(\\s*["']/["']`, "g"));
    if (registration.length !== 1) throw new Error(`無法辨識 ${file}`);
    add(project, "app", file, path!, registration[0]!, ast);
  }
  for (const [scope, file, p] of [["connection", server + "remoteConnection.ts", project], ["mobile", mobile, mobileProject]] as const) {
    const ast = (await p.program.getSourceFile(resolve(root, file)))!;
    walk(ast, node => {
      if (!isCallExpression(node)) return;
      const callee = node.expression.getText();
      const literal = node.arguments[0]?.getText().match(/^"([^"]+)"$/)?.[1];
      if (scope === "connection") {
        const m = callee.match(new RegExp(`^router\\.(${methods})$`));
        if (m && literal) add(p, scope, file, "/api/connection" + literal, m[1]!, node);
      } else {
        const m = callee.match(new RegExp(`^app\\.(${methods})$`));
        if (m && literal?.startsWith("/api/")) add(p, scope, file, literal, m[1]!, node);
        const chain = callee.match(new RegExp(`^app\\.route\\("(/api/[^"]+)"\\)[\\s\\S]*\\.(${methods})$`));
        if (chain) {
          const common: Node[] = [];
          walk(node.expression, child => {
            if (isCallExpression(child) && child.expression.getText().endsWith(".all")) common.push(...child.arguments);
          });
          add(p, scope, file, chain[1]!, chain[2]!, ...common, ...node.arguments);
        }
      }
    });
  }
  return result;
}

// Collect literal outcomes in each reachable function separately, not every status in a utility file.
// Propagated OS/upstream statuses remain open, never replaced by an invented finite list.
const edges = new Map<Node, Promise<Node[]>>();
function targets(node: Node, project: Project) {
  let cached = edges.get(node);
  if (cached) return cached;
  const calls: Node[] = [];
  walk(node, child => { if (isCallExpression(child)) calls.push(child); });
  cached = Promise.all(calls.map(async call => {
    const d = (await project.checker.getResolvedSignature(call))?.declaration;
    if (!d || !d.path.toLowerCase().startsWith(root.toLowerCase().replaceAll(sep, "/") + "/") || d.path.includes("/node_modules/") || d.path.endsWith(".d.ts")) return;
    return d.resolve();
  })).then(nodes => nodes.filter((n): n is Node => !!n));
  edges.set(node, cached);
  return cached;
}
const outcomes = new Map<Node, { status: number[]; codes: string[]; dynamic: string[] }>();
function extract(node: Node) {
  const prev = outcomes.get(node);
  if (prev) return prev;
  const source = node.getText();
  const status = [
    ...matches(source, /\.(?:status|sendStatus|writeHead)\(\s*(\d{3})\b/g),
    ...matches(source, /\bstatus(?:Code)?\s*[:=]\s*([1-5]\d\d)\b/g),
    ...matches(source, /\b(?:invalid|fail|error|badRequest|reject|failure)\([^;\n]*?,\s*([4-5]\d\d)(?:\s*[,)]|$)/gi),
  ].map(Number);
  if (/\.sendFile\(/.test(source)) status.push(206, 304, 416);
  const codes = [...matches(source, /\bcode:\s*"([A-Za-z][\w:-]+)"/g),
    ...matches(source, /\b(?:conflict|fileError)\([^;\n]+,\s*"([A-Za-z][\w:-]+)"\)/g)];
  const dynamic: string[] = [];
  function branches(value: Node) {
    if (isNumericLiteral(value) && /^[1-5]\d\d$/.test(value.text)) status.push(Number(value.text));
    if (isConditionalExpression(value)) { branches(value.whenTrue); branches(value.whenFalse); }
  }
  walk(node, child => {
    if ((isVariableDeclaration(child) || isPropertyAssignment(child)) && /^status(?:Code)?$/.test(child.name.getText()) && child.initializer) branches(child.initializer);
    if (!isCallExpression(child)) return;
    const name = child.expression.getText();
    if (/\.(?:parse|parseAsync)$/.test(name) && !/^(?:JSON|Date|Number|URL)\./.test(name)) status.push(400);
    const arg = child.arguments[0];
    if (arg && /^(?:res|response)\.(?:status|sendStatus)$/.test(name)) {
      branches(arg);
      if (!isNumericLiteral(arg)) dynamic.push(arg.getText());
    }
  });
  const result = { status, codes, dynamic };
  outcomes.set(node, result);
  return result;
}

async function streams() {
  const table: Record<string, NonNullable<Route["stream"]>> = {};
  function set(path: string, framing: "sse" | "ndjson", discriminator: string | null, events: string[], ...source: string[]) {
    table["/api/" + path] = { framing, discriminator, events: sorted(events), source };
  }
  const types = "packages/contracts/src/agent/types.ts";
  const single = "packages/contracts/src/singleAgent/types.ts";
  const tags = (s: string) => [...s.matchAll(/\btype:\s*((?:"\w+"\s*\|\s*)*"\w+")/g)].flatMap(m => matches(m[1]!, /"(\w+)"/g));
  const agent = tags((await load(types)).split("export type AgentEvent =")[1]!);
  for (const name of ["agent", "bot"]) set(name, "ndjson", "type", agent, types);
  set("singleAgent/run", "ndjson", "type", [...agent, ...tags((await load(single)).split("export type SingleAgentEvent =")[1]!)], types, single);
  const browser = "packages/tools/browser/src/protocol.ts";
  set("browser/stream", "ndjson", "type", tags((await load(browser)).split("export type BrowserStreamEvent =")[1]!), browser);
  const intro = server + "routes/bot/intro.ts";
  set("bot/intro", "ndjson", "type", matches(await load(intro), /send\(\{ type: "(\w+)"/g), intro);
  const ai = server + "utils/desktop/ai.ts";
  set("ai/generate", "sse", "type", matches(await load(ai), /(?:send\(\{|^\s+)\s*type: "(\w+)"/gm), ai);
  const pulse = "packages/contracts/src/desktop.ts";
  set("desktop/musicPulse", "sse", null, ["MusicPulseFrame"], pulse);
  const control = server + "utils/mcp/control.ts";
  set("mcp/control/events", "sse", "type", matches(await load(control), /data: \$\{JSON\.stringify\(\{ type: "(\w+)"/g), control);
  const ffEvents = server + "routes/ffmpeg/events.ts";
  set("ffmpeg/events", "sse", "type", matches(await load(ffEvents), /data: \{"type":"(\w+)"/g), ffEvents);
  const ff = "packages/ffmpeg/src/remote.ts";
  const ffText = await load(ff);
  set("ffmpeg/execute", "sse", "event", [...matches(ffText, /(?:send|finish)\("(\w+)"/g), ...matches(ffText.match(/for \(const event of \[([^\]]+)\]/)![1]!, /"(\w+)"/g)], ff);
  return table;
}

try {
  const configs = ["server", "mobile"].map(name => resolve(root, "apps/desktop", name, "tsconfig.json"));
  const snapshot = await api.updateSnapshot({ openProjects: configs });
  const registrations = await mounts(snapshot.getProject(configs[0]!)!, snapshot.getProject(configs[1]!)!);
  const streamTypes = await streams();
  // The desktop IPC adapter forwards the helper's structured errors across the Rust boundary.
  const updaterFile = "crates/codaCore/src/bin/codaUpdate.rs";
  const helperStatuses = matches(await load(updaterFile), /=>\s*\((\d{3}),\s*(?:true|false)\)/g).map(Number);
  if (!helperStatuses.length) throw new Error("無法辨識桌面更新助手的錯誤狀態");
  const routes: Route[] = [];
  for (const { handlers, project, ...route } of registrations) {
    const seen = new Set(handlers);
    for (const node of seen) for (const child of await targets(node, project)) seen.add(child);
    const evidence = [...seen].map(extract);
    if (route.path === "/api/desktop/update/apply" || route.path === "/api/desktop/update/download") {
      evidence.push({ status: helperStatuses, codes: [], dynamic: [] });
    }
    const sendsOnlyNoContent = handlers.some(n => /(?:res|response)\.sendStatus\(204\)/.test(n.getText()))
      && !handlers.some(n => /\.(?:json|send|sendFile)\(/.test(n.getText()));
    const status = new Set([...(sendsOnlyNoContent ? [] : [200]), ...evidence.flatMap(e => e.status)]);
    routes.push({ ...route, status: [...status].sort((a, b) => a - b), errorCodes: sorted(evidence.flatMap(e => e.codes)),
      dynamicStatus: sorted(evidence.flatMap(e => e.dynamic)), stream: streamTypes[route.path] });
  }
  const response = "packages/serverKit/src/response.ts";
  const source = await load(response);
  const fileTable = source.match(/const fileErrorStatus:[^{]+\{([^}]+)\}/)![1]!;
  const output = apiInventorySchema.parse({ version: 1, shared: {
    fileErrorStatus: Object.fromEntries([...fileTable.matchAll(/(\w+):\s*(\d+)/g)].map(m => [m[1], Number(m[2])])),
    fallback: 500, sources: [response, server + "app.ts", server + "lib/desktop.ts", server + "lib/restrictedDevice.ts", server + "utils/mobileLink/index.ts", server + "remoteConnection.ts", mobile, "apps/desktop/shell/src/connection.ts", "apps/desktop/shell/src/updater.ts", "apps/desktop/shell/src/update.rs", updaterFile],
    notes: ["status/errorCodes are static candidates, not unconditional outcomes. Shared middleware, filesystem/upstream errors and dynamicStatus also apply.",
      "app: verified client and route-specific middleware can reject before dispatch. JSON body parsing 400/413; desktop gate 403/404. Transport/relay may forward the original upstream status and data.code.",
      "Default Express HEAD for GET and automatic OPTIONS are implicit. SSE without event: uses message; comments are keepalives. NDJSON is not SSE."],
  }, routes: routes.sort((a, b) => a.path < b.path ? -1 : a.path > b.path ? 1 : a.method.localeCompare(b.method)) });
  const path = resolve(root, "packages/contracts/frontendApi.json");
  await writeAtomic(path, `{\n  "version": 1,\n  "shared": ${JSON.stringify(output.shared)},\n  "routes": [\n    ${output.routes.map(row => JSON.stringify(row)).join(",\n    ")}\n  ]\n}\n`);
  console.log(`${output.routes.length} routes → ${relative(root, path)}`);
} finally { await api.close(); }
