import { resolve } from "node:path";
import { readFile } from "@coda/file";
import { apiInventorySchema } from "../src/apiInventory.ts";
import { clientFiles } from "./exportClientApi.ts";
import { workspaceAgentScopes, workspaceToolSubsets } from "../src/workspace.ts";

const root = resolve(import.meta.dirname, "../../..");
const inventoryPath = resolve(root, "packages/contracts/frontendApi.json");
const raw = await readFile(inventoryPath, "utf8");
const inventory = apiInventorySchema.parse(JSON.parse(raw));
console.log(`Validated ${inventory.routes.length} routes in packages/contracts/frontendApi.json`);

// ---- 协作空间工具包防漂移核对（设计 workWorkspaceToolkitDesign §8）----
// 唯一工具目录在 crates/codaWork/src/toolCatalog.rs，路由唯一登记表与「路由 → 工具 / 只给真人」归类在
// crates/codaRuntime/src/routes/workspaceCollab/mod.rs。这里逐行解析两处，与 frontendApi.json、packages/bot 的工具组与审查分级、
// 桌面工具行标签、插件保留名单、污点来源、团队排除、远端 Worker MCP、Agent scope 与权威设计文档交叉核对；任一处漏登记即失败。

const read = (path: string) => readFile(resolve(root, path), "utf8").then(text => text.replaceAll("\r\n", "\n"));
const problems: string[] = [];
const fail = (message: string) => problems.push(message);

// 按同一生成入口检查跨端登记。显式校验只读，不在构建时生成或改写源码。
for (const [path, content] of Object.entries(clientFiles(inventory))) {
  if (await read(path) !== content) fail(path + " 与客户端契约不同步，请重新导出");
}
console.log("Native and Vue client routes: " + inventory.routes.filter(item => item.client).length);

type Risk = "read" | "write" | "guarded" | "ownerCard" | "localOwner";
type Exit = "everywhere" | "local" | "botOnly";
type CatalogTool = { name: string; risk: Risk; subset: string; exit: Exit; untrusted: boolean };

const riskNames: Record<string, Risk> = { ReadRisk: "read", Write: "write", Guarded: "guarded", OwnerCard: "ownerCard", OwnerOnly: "localOwner" };
const exitNames: Record<string, Exit> = { Everywhere: "everywhere", Local: "local", BotOnly: "botOnly" };
const camel = (value: string) => value.charAt(0).toLowerCase() + value.slice(1);
const sameSet = (label: string, actual: Iterable<string>, expected: Iterable<string>) => {
  const a = new Set(actual);
  const e = new Set(expected);
  const missing = [...e].filter(item => !a.has(item));
  const extra = [...a].filter(item => !e.has(item));
  if (missing.length) fail(`${label} 缺少：${missing.join(", ")}`);
  if (extra.length) fail(`${label} 多出：${extra.join(", ")}`);
};
const sliceBetween = (text: string, start: string, end: string, label: string) => {
  const from = text.indexOf(start);
  const to = from < 0 ? -1 : text.indexOf(end, from + start.length);
  if (from < 0 || to < 0) {
    fail(`找不到 ${label}（${start}）：书写格式变化后须同步本脚本`);
    return "";
  }
  return text.slice(from, to);
};

const [catalogRs, collabRs, botTs, labelsTs, installerRs, guardRs, entriesRs, workerMcpTs, workerAuthTs, designMd] = await Promise.all([
  read("crates/codaWork/src/toolCatalog.rs"),
  read("crates/codaRuntime/src/routes/workspaceCollab/mod.rs"),
  read("packages/bot/src/index.ts"),
  read("apps/desktop/web/src/components/bot/botToolLabels.ts"),
  read("crates/codaRuntime/src/plugins/installer.rs"),
  read("crates/codaRuntime/src/approval/guard.rs"),
  read("crates/codaRuntime/src/tools/entries.rs"),
  read("apps/workspace/src/mcp.ts"),
  read("apps/workspace/src/auth.ts"),
  read("docs/workWorkspaceToolkitDesign.md"),
]);

// 1. 工具目录
const catalog: CatalogTool[] = [];
for (const match of catalogRs.matchAll(/tool\("(\w+)",\s*(\w+),\s*(\w+),\s*(\w+),\s*(true|false),/g)) {
  const [, name, risk, subset, exit, untrusted] = match as unknown as [string, string, string, string, string, string];
  const mappedRisk = riskNames[risk];
  const mappedExit = exitNames[exit];
  if (!mappedRisk || !mappedExit) {
    fail(`工具目录 ${name} 的风险或出口无法识别：${risk} / ${exit}`);
    continue;
  }
  catalog.push({ name, risk: mappedRisk, subset: camel(subset), exit: mappedExit, untrusted: untrusted === "true" });
}
const toolNames = catalog.map(tool => tool.name);
if (catalog.length < 30) fail(`工具目录只解析出 ${catalog.length} 个工具：toolCatalog.rs 的 tool(...) 书写格式变化后须同步本脚本`);
if (new Set(toolNames).size !== toolNames.length) fail("工具目录存在重名工具");
const grantableMatch = /pub const grantable: \[Self; \d+\] = \[([^\]]+)\]/.exec(catalogRs);
sameSet(
  "contracts workspaceToolSubsets 对照 Rust WorkspaceToolSubset::grantable",
  workspaceToolSubsets,
  (grantableMatch?.[1] ?? "").split(",").map(item => camel(item.trim().replace(/^Self::/, ""))).filter(Boolean),
);

// 2. 路由登记表与归类
const tableRoutes = [...collabRs.matchAll(/\("(GET|POST|PUT|PATCH|DELETE)",\s*"(\/api\/workspace\/[^"]+)",\s*Op::(\w+)\)/g)]
  .map(([, method, path, op]) => ({ method: method!, path: path!, op: op! }));
const bindingBody = sliceBetween(collabRs, "fn binding(self) -> RouteBinding", "\n    }\n", "Op::binding");
const bindings = new Map<string, { tools: string[] } | { humanOnly: string }>();
for (const [, op, kind, body] of bindingBody.matchAll(/Op::(\w+) => (Tools|HumanOnly)\(([^\n]*)\),\n/g)) {
  if (kind === "Tools") bindings.set(op!, { tools: [...body!.matchAll(/"(\w+)"/g)].map(m => m[1]!) });
  else {
    const reason = /^"(.+)"$/.exec(body!.trim())?.[1] ?? "";
    if (!reason.trim()) fail(`只给真人的路由 Op::${op} 缺少理由`);
    bindings.set(op!, { humanOnly: reason });
  }
}
sameSet("Op::binding 归类 对照 routeTable", bindings.keys(), tableRoutes.map(route => route.op));
sameSet(
  "frontendApi.json 协作空间路由 对照 routeTable",
  inventory.routes.filter(route => route.source.startsWith("crates/codaRuntime/src/routes/workspaceCollab/")).map(route => `${route.method} ${route.path}`),
  tableRoutes.map(route => `${route.method} ${route.path}`),
);
const routedTools = new Set<string>();
for (const [op, binding] of bindings) {
  if (!("tools" in binding)) continue;
  for (const name of binding.tools) {
    if (!toolNames.includes(name)) fail(`Op::${op} 归到了目录里不存在的工具 ${name}`);
    routedTools.add(name);
  }
}
// 没有 HTTP 路由的工具只允许这些（纯界面跳转）。
const routelessTools = new Set(["openInWorkspace"]);
for (const name of toolNames) {
  if (!routedTools.has(name) && !routelessTools.has(name)) fail(`工具 ${name} 没有对应任何协作空间路由：请在 Op::binding 里归类`);
}

// 3. packages/bot：工具常量、进度文案、审查分级
const workspaceToolsBlock = sliceBetween(botTs, "export const workspaceTools = {", "} as const;", "packages/bot workspaceTools");
const botEntries = [...workspaceToolsBlock.matchAll(/^\s+(\w+): "(\w+)",$/gm)].map(([, key, name]) => ({ key: key!, name: name! }));
sameSet("packages/bot workspaceTools", botEntries.map(entry => entry.name), toolNames);
for (const name of toolNames) {
  if (!new RegExp(`^\\s+${name}: "正在`, "m").test(botTs)) fail(`packages/bot 缺少 ${name} 的进度文案`);
}
const keyOf = new Map(botEntries.map(entry => [entry.name, entry.key]));
const autoBlock = sliceBetween(botTs, "const autoTools = new Set<string>([", "]);", "packages/bot autoTools");
const cardBlock = sliceBetween(botTs, "const workspaceCardTools = new Set<string>([", "]);", "packages/bot workspaceCardTools");
const writeBlock = sliceBetween(botTs, "const workspaceWriteReasons: Record<string, string> = {", "};", "packages/bot workspaceWriteReasons");
const reviewBlock = sliceBetween(botTs, "function reviewWorkspaceTool(", "\n}\n", "packages/bot reviewWorkspaceTool");
for (const tool of catalog) {
  const ref = `workspaceTools.${keyOf.get(tool.name) ?? "?"}`;
  const has = (block: string) => new RegExp(`${ref.replace(".", "\\.")}\\b`).test(block);
  const where =
    tool.risk === "read" ? (has(autoBlock) ? "" : "autoTools")
    : tool.risk === "ownerCard" ? (has(cardBlock) ? "" : "workspaceCardTools")
    : tool.risk === "write" || tool.risk === "guarded" ? (has(writeBlock) ? "" : "workspaceWriteReasons")
    : has(autoBlock) || has(reviewBlock) ? "" : "reviewWorkspaceTool / autoTools";
  if (where) fail(`packages/bot 审查分级漏登记 ${tool.name}（${tool.risk}）：应在 ${where}`);
}

// 4. 桌面工具行标签、插件保留名单、污点来源、团队排除
for (const { key, name } of botEntries) {
  if (!labelsTs.includes(`[workspaceTools.${key}]:`)) fail(`botToolLabels.ts 缺少 ${name} 的动作标签`);
}
for (const name of toolNames) {
  if (!installerRs.includes(`"${name}"`)) fail(`plugins/installer.rs 保留名单缺少 ${name}`);
}
const taintBlock = sliceBetween(guardRs, "const taintSources: &[&str] = &[", "];", "approval/guard.rs taintSources");
for (const tool of catalog) {
  if (tool.untrusted && !taintBlock.includes(`"${tool.name}"`)) fail(`approval/guard.rs taintSources 缺少不可信来源 ${tool.name}`);
}
const teamBlock = sliceBetween(entriesRs, "fn excludedFromTeam(name: &str) -> bool {", "\n}\n", "tools/entries.rs excludedFromTeam");
for (const tool of catalog) {
  if ((tool.risk === "ownerCard" || tool.risk === "guarded") && !teamBlock.includes(`"${tool.name}"`)) {
    fail(`tools/entries.rs excludedFromTeam 缺少需主人授权卡的 ${tool.name}（团队成员没有主人授权通道）`);
  }
}

// 5. 远端 Worker MCP 与 Agent scope
sameSet(
  "apps/workspace/src/mcp.ts 远端工具 对照目录中出口为 Everywhere 的工具",
  [...workerMcpTs.matchAll(/^\s+name: "(workspace\w+)",$/gm)].map(match => match[1]!),
  catalog.filter(tool => tool.exit === "everywhere").map(tool => tool.name),
);
const workerScopes = sliceBetween(workerAuthTs, "export const allowedAgentScopes = [", "] as const;", "apps/workspace/src/auth.ts allowedAgentScopes");
sameSet("apps/workspace allowedAgentScopes 对照 contracts workspaceAgentScopes", [...workerScopes.matchAll(/"([\w:]+)"/g)].map(m => m[1]!), workspaceAgentScopes);

// 6. 权威设计文档：每个工具与每条路由都须出现在映射表里
for (const name of toolNames) {
  if (!designMd.includes(`\`${name}\``)) fail(`docs/workWorkspaceToolkitDesign.md 未登记工具 ${name}`);
}
for (const route of tableRoutes) {
  if (!designMd.includes(`\`${route.path}\``)) fail(`docs/workWorkspaceToolkitDesign.md 未登记路由 ${route.method} ${route.path}`);
}

if (problems.length) {
  console.error(`协作空间工具包登记不一致（${problems.length} 处）：\n- ${problems.join("\n- ")}`);
  process.exit(1);
}
const humanOnlyCount = [...bindings.values()].filter(binding => "humanOnly" in binding).length;
console.log(`Validated workspace toolkit: ${catalog.length} tools, ${tableRoutes.length} routes (${humanOnlyCount} human-only) in sync`);
