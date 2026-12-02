import { z } from "zod";
import type { CanvasToolCall } from "./agent/toolCalls.ts";

export type { CanvasToolCall } from "./agent/toolCalls.ts";

export interface NodeToolInfo {
  nodeId: string;
  name: `node:${string}`;
  nodeLabel?: string;
  description: string;
  parameters: Record<string, unknown>;
}

export interface NodeToolCall {
  nodeId: string;
  name: `node:${string}`;
  args: Record<string, unknown>;
}

export interface NodeToolsContext {
  readonly tools: NodeToolInfo[];
  readonly version: number;
  list(nodeIds: string[], names?: string[]): IterableIterator<NodeToolInfo>;
  call(request: NodeToolCall, signal?: AbortSignal): Promise<unknown>;
}

export interface CanvasInfo {
  id: string;
  tools: NodeToolInfo[];
}

export interface CanvasContext extends CanvasInfo {
  getNodeLabel?(nodeId: string): string | undefined;
  call(request: CanvasToolCall, signal?: AbortSignal): Promise<unknown>;
}

const nodeId = z.string().min(1).max(256);
const position = z.strictObject({ x: z.number().finite(), y: z.number().finite() });
const canvasId = nodeId.optional();
const cursor = z.string().min(1).max(4096).optional();
const nodeIds = z.array(nodeId).min(1).max(20);

export const canvasSchemas = {
  getCanvas: z.strictObject({
    canvasId,
    include: z.array(z.enum(["canvases", "nodeTypes"])).max(2).optional(),
    cursor,
    limit: z.number().int().min(1).max(100).default(30),
  }),
  findCanvasNodes: z.strictObject({
    canvasId,
    query: z.string().max(200).optional().describe("Node ID, name, or exact on-screen number such as #4. The returned serial is the on-screen number; edges still use id."),
    types: z.array(nodeId).max(20).optional(),
    selectedOnly: z.boolean().optional(),
    cursor,
    limit: z.number().int().min(1).max(100).default(30),
  }),
  getCanvasNodes: z.strictObject({
    canvasId,
    nodeIds: nodeIds.refine(value => new Set(value).size === value.length, "nodeIds 不能重复，请先去重"),
    fields: z.array(z.enum(["label", "type", "position", "ports", "data", "outputs"])).max(6).default(["label", "type", "position"]),
    dataKeys: z.array(nodeId).min(1).max(20).optional(),
    path: z.array(z.string().max(256)).min(1).max(64)
      .refine(value => ["label", "type", "position", "ports", "data", "outputs"].includes(value[0]!), "path 必须从节点投影字段开始")
      .refine(value => new TextEncoder().encode(JSON.stringify(value)).byteLength <= 2048, "path 的 JSON UTF-8 长度不能超过 2048 字节").optional(),
    valueOffset: z.number().int().min(0).default(0),
    valueLimit: z.number().int().min(1).max(100).default(30),
    textOffset: z.number().int().min(0).default(0),
    textLimit: z.number().int().min(1).max(4000).default(1000),
    cursor,
  }).refine(value => Boolean(value.path) || (value.textOffset === 0 && value.valueOffset === 0), "textOffset 或 valueOffset 大于 0 时必须提供 path"),
  getCanvasEdges: z.strictObject({
    canvasId,
    nodeIds: nodeIds.optional(),
    direction: z.enum(["incoming", "outgoing", "both"]).default("both"),
    cursor,
    limit: z.number().int().min(1).max(200).default(100),
  }),
  getNodeTools: z.strictObject({
    canvasId,
    nodeIds: nodeIds.refine(value => new Set(value).size === value.length, "nodeIds 不能重复，请先去重"),
    names: z.array(nodeId).min(1).max(20).optional(),
    cursor,
    limit: z.number().int().min(1).max(50).default(20),
  }),
  addCanvas: z.strictObject({ name: z.string().trim().min(1).max(120).optional() }),
  switchCanvas: z.strictObject({ canvasId: z.string().min(1).max(256) }),
  renameCanvas: z.strictObject({ canvasId: z.string().min(1).max(256).optional(), name: z.string().trim().min(1).max(120) }),
  addNode: z.strictObject({ type: z.string().min(1), position, label: z.string().trim().min(1).max(200).optional() }),
  deleteNodes: z.strictObject({ nodeIds: z.array(nodeId).min(1).max(64) }),
  moveNodes: z.strictObject({ moves: z.array(z.strictObject({ nodeId, position })).min(1).max(64) }),
  renameNodes: z.strictObject({ renames: z.array(z.strictObject({ nodeId, label: z.string().trim().min(1).max(200) })).min(1).max(64) }),
  connectNodes: z.strictObject({
    connections: z.array(z.strictObject({ source: nodeId, sourceHandle: z.string().min(1), target: nodeId, targetHandle: z.string().min(1) })).min(1).max(64),
  }),
  deleteEdges: z.strictObject({ edgeIds: z.array(z.string().min(1).max(256)).min(1).max(64) }),
  selectNodes: z.strictObject({ nodeIds: z.array(nodeId) }),
  arrangeCanvas: z.strictObject({}),
  fitCanvas: z.strictObject({ nodeIds: z.array(nodeId).optional() }),
  nodeTools: z.strictObject({ nodeId, name: z.templateLiteral(["node:", z.string().regex(/^[a-z][a-zA-Z0-9]{0,63}$/)]), args: z.record(z.string(), z.json()) }),
};

export type CanvasOperationName = keyof typeof canvasSchemas;
export type CanvasRequest = {
  [Name in CanvasOperationName]: { name: Name; args: z.output<(typeof canvasSchemas)[Name]> };
}[CanvasOperationName];

export const canvasOperations = [
  { name: "getCanvas", label: "工作台概览", description: "Read the active workbench's ID, node count, edge count, selection count, and viewport; does not return all nodes, edges, or functions. include optionally adds canvases (workbench list) or nodeTypes (availableNodeTypes), sharing cursor/limit pagination. If node IDs are known, read nodes directly. Every read tool returns at most 64 KiB per call with hasMore/nextCursor; to continue paging keep the original parameters and replace only cursor. Re-query if the cursor is invalid. Optional canvasId checks that the target is still the active workbench. Never edit workbench JSON directly.", parameters: canvasSchemas.getCanvas },
  { name: "findCanvasNodes", label: "查找工作台节点", description: "Filter nodes by query (node ID or full name), types, and selectedOnly, or page through all nodes when filters are omitted. Returns brief nodes info (name preview up to 512 characters, no body or function definitions). limit defaults to 30, max 100; scans at most 2000 nodes per call. totalNodes is the workbench total, not the match count; selectedOnly uses the selection state at each page read, not a frozen snapshot. If hasMore is true, keep scanning with nextCursor even when nodes is empty. To process all nodes, finish batch by batch keeping only summaries and cursors instead of piling page details into context.", parameters: canvasSchemas.findCanvasNodes },
  { name: "getCanvasNodes", label: "读取节点详情", description: "Read up to 20 known, unique nodeIds. fields defaults to label/type/position; add ports, data, or outputs as needed. dataKeys selects own properties of data only. path reads a nested value under a projected field, e.g. ['data','promptModel'], own properties only; ports maps to data.handles. path returns value: arrays/objects page by valueOffset/valueLimit (default 30, max 100), strings by textOffset/textLimit (default 1000, max 4000 characters). path is required when textOffset or valueOffset is greater than 0. Check each node's truncated path, total, and nextOffset and continue reading along that path; never treat truncated data as complete. For existing text file paths, use the file read tool. Response limit is 64 KiB; when hasMore, keep the parameters and continue with nextCursor.", parameters: canvasSchemas.getCanvasNodes },
  { name: "getCanvasEdges", label: "读取工作台连线", description: "Page through edges around nodeIds; direction is incoming/outgoing/both, default both. Omit nodeIds to page through all edges. limit defaults to 100, max 200; scans at most 2000 edges per call. totalEdges is the workbench total, not the match count. Returns edges plus pagination; if edges is empty but hasMore is true, continue with nextCursor. When tracing upstream, expand one level at a time instead of the whole graph.", parameters: canvasSchemas.getCanvasEdges },
  { name: "getNodeTools", label: "查询节点函数", description: "List the functions actually registered on up to 20 unique nodeIds. names filters by full node:functionName; limit defaults to 20, max 50. Returns nodeTools items with nodeId/name/description/parameters; function schemas are complete, and an oversized item returns an explicit error. Build arguments from the returned schema before calling nodeTools; never guess function names or parameters. When hasMore, continue with nextCursor.", parameters: canvasSchemas.getNodeTools },
  { name: "addCanvas", label: "新增工作台", description: "Create an empty workbench JSON in the current workspace and switch to it. name is optional and excludes the .json extension; if omitted, an unused 工作台N name is used. Existing files are never overwritten. Returns the new workbench state; later calls this turn can add nodes to it.", parameters: canvasSchemas.addCanvas },
  { name: "switchCanvas", label: "切换工作台", description: "Switch the active workbench. Get canvasId first from paged getCanvas({include:['canvases']}). Waits for pending changes to save and returns the new workbench overview; later operations this turn apply to the new workbench.", parameters: canvasSchemas.switchCanvas },
  { name: "renameCanvas", label: "重命名工作台", description: "Rename a workbench in the current workspace and its JSON file. Omit canvasId to rename the active workbench; name excludes the .json extension. Never overwrites existing files. Returns the active workbench overview after the operation.", parameters: canvasSchemas.renameCanvas },
  { name: "addNode", label: "新增节点", description: "Add a node to the active workbench at workbench coordinates position. type must come from availableNodeTypes in getCanvas({include:['nodeTypes']}). Returns the new node; query its functions with getNodeTools as needed.", parameters: canvasSchemas.addNode },
  { name: "deleteNodes", label: "删除节点", description: "Delete nodes by nodeIds from the active workbench, along with their edges. Parent and child nodes may be deleted in the same batch; if any node fails validation, nothing is applied. Returns removedEdgeCount, up to 100 removedEdgeIds, and truncated; truncation only shortens the receipt, not the deletion.", parameters: canvasSchemas.deleteNodes },
  { name: "moveNodes", label: "移动节点", description: "Move multiple nodes on the active workbench to their own workbench coordinates position. If any item fails validation, nothing is applied.", parameters: canvasSchemas.moveNodes },
  { name: "renameNodes", label: "重命名节点", description: "Rename the display labels of multiple nodes on the active workbench. If any item fails validation, nothing is applied.", parameters: canvasSchemas.renameNodes },
  { name: "connectNodes", label: "连接节点", description: "Connect output ports sourceHandle to input ports targetHandle on the active workbench, multiple connections per call. Confirm nodes and ports first via the ports field of getCanvasNodes. Workbench and node connection rules apply; if any item fails validation, nothing is applied.", parameters: canvasSchemas.connectNodes },
  { name: "deleteEdges", label: "删除连线", description: "Delete edges by edgeIds from the active workbench. If any item fails validation, nothing is applied.", parameters: canvasSchemas.deleteEdges },
  { name: "selectNodes", label: "选择节点", description: "Select the nodes in nodeIds on the active workbench; pass an empty array to clear the selection.", parameters: canvasSchemas.selectNodes },
  { name: "arrangeCanvas", label: "整理工作台", description: "Auto-arrange all top-level nodes of the active workbench left to right by actual size and edges, then fit the view. Child nodes keep relative positions; content, edges, and selection are unchanged and no generation is triggered. Returns arrangedCount, up to 100 arrangedNodeIds, truncated, and viewport; truncated only shortens the ID receipt. Refuses when node sizes are not ready or a node is immovable. Use only to arrange the whole workbench; use moveNodes for local adjustments and fitCanvas just to view.", parameters: canvasSchemas.arrangeCanvas },
  { name: "fitCanvas", label: "适应工作台", description: "Fit the active workbench viewport to the nodes in nodeIds, or all nodes if omitted. Returns fitted, viewport, and nodeCount; with nodeIds also up to 100 nodeIds and truncated, which only affects the receipt.", parameters: canvasSchemas.fitCanvas },
  { name: "nodeTools", label: "调用节点函数", description: "Call a registered node:functionName on an active-workbench node. First read the function's full parameters with getNodeTools, then fill args per that schema. New nodes can be queried and called in the same turn. Never edit workbench JSON in place of node functions. The return value depends on the function; the 64 KiB limit of the five workbench read tools does not apply here.", parameters: canvasSchemas.nodeTools },
] as const;
