import { call } from "@coda/host";
import type { ToolPluginV2 } from "@coda/tools-scaffold/runtime";

type JsonValue = string | number | boolean | null | JsonValue[] | { [key: string]: JsonValue };
type JsonSchema = { [key: string]: JsonValue };

const nodeIdSchema: JsonSchema = { type: "string", minLength: 1, maxLength: 256 };
const positionSchema: JsonSchema = {
  type: "object",
  properties: { x: { type: "number" }, y: { type: "number" } },
  required: ["x", "y"],
  additionalProperties: false,
};
const cursorSchema: JsonSchema = { type: "string", minLength: 1, maxLength: 4096 };
const nodeIdsSchema: JsonSchema = { type: "array", items: nodeIdSchema, minItems: 1, maxItems: 20 };
const projectionFields = ["label", "type", "position", "ports", "data", "outputs"] as const;

type CanvasOperationSpec = {
  name: string;
  description: string;
  parameters: JsonSchema;
  validate?: (args: Record<string, unknown>) => void;
};

function isFiniteNumber(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

function isStringInRange(value: unknown, min: number, max: number): value is string {
  return typeof value === "string" && value.length >= min && value.length <= max;
}

function checkUniqueNodeIds(value: unknown, max: number, min = 1) {
  if (!Array.isArray(value) || value.length < min || value.length > max) throw new Error("nodeIds 参数无效");
  const seen = new Set<string>();
  for (const item of value) {
    if (!isStringInRange(item, 1, 256)) throw new Error("nodeId 无效");
    if (seen.has(item)) throw new Error("nodeIds 不能重复，请先去重");
    seen.add(item);
  }
}

const canvasOperations: readonly CanvasOperationSpec[] = [
  {
    name: "getCanvas",
    description: "Read the active workbench's ID, node count, edge count, selection count, and viewport; does not return all nodes, edges, or functions. include optionally adds canvases (workbench list) or nodeTypes (availableNodeTypes), sharing cursor/limit pagination. If node IDs are known, read nodes directly. Every read tool returns at most 64 KiB per call with hasMore/nextCursor; to continue paging keep the original parameters and replace only cursor. Re-query if the cursor is invalid. Optional canvasId checks that the target is still the active workbench. Never edit workbench JSON directly.",
    parameters: {
      type: "object",
      properties: {
        canvasId: nodeIdSchema,
        include: { type: "array", items: { type: "string", enum: ["canvases", "nodeTypes"] }, maxItems: 2 },
        cursor: cursorSchema,
        limit: { type: "integer", minimum: 1, maximum: 100, default: 30 },
      },
      additionalProperties: false,
    },
  },
  {
    name: "findCanvasNodes",
    description: "Filter nodes by query (node ID or full name), types, and selectedOnly, or page through all nodes when filters are omitted. Returns brief nodes info (name preview up to 512 characters, no body or function definitions). limit defaults to 30, max 100; scans at most 2000 nodes per call. totalNodes is the workbench total, not the match count; selectedOnly uses the selection state at each page read, not a frozen snapshot. If hasMore is true, keep scanning with nextCursor even when nodes is empty. To process all nodes, finish batch by batch keeping only summaries and cursors instead of piling page details into context.",
    parameters: {
      type: "object",
      properties: {
        canvasId: nodeIdSchema,
        query: { type: "string", maxLength: 200, description: "Node ID, name, or exact on-screen number such as #4. The returned serial is the on-screen number; edges still use id." },
        types: { type: "array", items: nodeIdSchema, maxItems: 20 },
        selectedOnly: { type: "boolean" },
        cursor: cursorSchema,
        limit: { type: "integer", minimum: 1, maximum: 100, default: 30 },
      },
      additionalProperties: false,
    },
  },
  {
    name: "getCanvasNodes",
    description: "Read up to 20 known, unique nodeIds. fields defaults to label/type/position; add ports, data, or outputs as needed. dataKeys selects own properties of data only. path reads a nested value under a projected field, e.g. ['data','promptModel'], own properties only; ports maps to data.handles. path returns value: arrays/objects page by valueOffset/valueLimit (default 30, max 100), strings by textOffset/textLimit (default 1000, max 4000 characters). path is required when textOffset or valueOffset is greater than 0. Check each node's truncated path, total, and nextOffset and continue reading along that path; never treat truncated data as complete. For existing text file paths, use the file read tool. Response limit is 64 KiB; when hasMore, keep the parameters and continue with nextCursor.",
    parameters: {
      type: "object",
      properties: {
        canvasId: nodeIdSchema,
        nodeIds: nodeIdsSchema,
        fields: { type: "array", items: { type: "string", enum: [...projectionFields] }, maxItems: 6, default: ["label", "type", "position"] },
        dataKeys: { type: "array", items: nodeIdSchema, minItems: 1, maxItems: 20 },
        path: { type: "array", items: { type: "string", maxLength: 256 }, minItems: 1, maxItems: 64 },
        valueOffset: { type: "integer", minimum: 0, default: 0 },
        valueLimit: { type: "integer", minimum: 1, maximum: 100, default: 30 },
        textOffset: { type: "integer", minimum: 0, default: 0 },
        textLimit: { type: "integer", minimum: 1, maximum: 4000, default: 1000 },
        cursor: cursorSchema,
      },
      required: ["nodeIds"],
      additionalProperties: false,
    },
    validate(args) {
      checkUniqueNodeIds(args.nodeIds, 20);
      if (args.path !== undefined) {
        if (!Array.isArray(args.path) || !args.path.length || args.path.length > 64) throw new Error("path 参数无效");
        if (!projectionFields.includes(args.path[0] as (typeof projectionFields)[number])) throw new Error("path 必须从节点投影字段开始");
      } else if ((typeof args.textOffset === "number" && args.textOffset > 0) || (typeof args.valueOffset === "number" && args.valueOffset > 0)) {
        throw new Error("textOffset 或 valueOffset 大于 0 时必须提供 path");
      }
    },
  },
  {
    name: "getCanvasEdges",
    description: "Page through edges around nodeIds; direction is incoming/outgoing/both, default both. Omit nodeIds to page through all edges. limit defaults to 100, max 200; scans at most 2000 edges per call. totalEdges is the workbench total, not the match count. Returns edges plus pagination; if edges is empty but hasMore is true, continue with nextCursor. When tracing upstream, expand one level at a time instead of the whole graph.",
    parameters: {
      type: "object",
      properties: {
        canvasId: nodeIdSchema,
        nodeIds: nodeIdsSchema,
        direction: { type: "string", enum: ["incoming", "outgoing", "both"], default: "both" },
        cursor: cursorSchema,
        limit: { type: "integer", minimum: 1, maximum: 200, default: 100 },
      },
      additionalProperties: false,
    },
  },
  {
    name: "getNodeTools",
    description: "List the functions actually registered on up to 20 unique nodeIds. names filters by full node:functionName; limit defaults to 20, max 50. Returns nodeTools items with nodeId/name/description/parameters; function schemas are complete, and an oversized item returns an explicit error. Build arguments from the returned schema before calling nodeTools; never guess function names or parameters. When hasMore, continue with nextCursor.",
    parameters: {
      type: "object",
      properties: {
        canvasId: nodeIdSchema,
        nodeIds: nodeIdsSchema,
        names: { type: "array", items: nodeIdSchema, minItems: 1, maxItems: 20 },
        cursor: cursorSchema,
        limit: { type: "integer", minimum: 1, maximum: 50, default: 20 },
      },
      required: ["nodeIds"],
      additionalProperties: false,
    },
    validate(args) {
      checkUniqueNodeIds(args.nodeIds, 20);
    },
  },
  {
    name: "addCanvas",
    description: "Create an empty workbench JSON in the current workspace and switch to it. name is optional and excludes the .json extension; if omitted, an unused 工作台N name is used. Existing files are never overwritten. Returns the new workbench state; later calls this turn can add nodes to it.",
    parameters: {
      type: "object",
      properties: { name: { type: "string", minLength: 1, maxLength: 120 } },
      additionalProperties: false,
    },
  },
  {
    name: "switchCanvas",
    description: "Switch the active workbench. Get canvasId first from paged getCanvas({include:['canvases']}). Waits for pending changes to save and returns the new workbench overview; later operations this turn apply to the new workbench.",
    parameters: {
      type: "object",
      properties: { canvasId: nodeIdSchema },
      required: ["canvasId"],
      additionalProperties: false,
    },
  },
  {
    name: "renameCanvas",
    description: "Rename a workbench in the current workspace and its JSON file. Omit canvasId to rename the active workbench; name excludes the .json extension. Never overwrites existing files. Returns the active workbench overview after the operation.",
    parameters: {
      type: "object",
      properties: {
        canvasId: nodeIdSchema,
        name: { type: "string", minLength: 1, maxLength: 120 },
      },
      required: ["name"],
      additionalProperties: false,
    },
  },
  {
    name: "addNode",
    description: "Add a node to the active workbench at workbench coordinates position. type must come from availableNodeTypes in getCanvas({include:['nodeTypes']}). Returns the new node; query its functions with getNodeTools as needed.",
    parameters: {
      type: "object",
      properties: {
        type: { type: "string", minLength: 1 },
        position: positionSchema,
        label: { type: "string", minLength: 1, maxLength: 200 },
      },
      required: ["type", "position"],
      additionalProperties: false,
    },
    validate(args) {
      const pos = args.position as { x?: unknown; y?: unknown } | undefined;
      if (!pos || !isFiniteNumber(pos.x) || !isFiniteNumber(pos.y)) throw new Error("position 坐标无效");
    },
  },
  {
    name: "deleteNodes",
    description: "Delete nodes by nodeIds from the active workbench, along with their edges. Parent and child nodes may be deleted in the same batch; if any node fails validation, nothing is applied. Returns removedEdgeCount, up to 100 removedEdgeIds, and truncated; truncation only shortens the receipt, not the deletion.",
    parameters: {
      type: "object",
      properties: { nodeIds: { type: "array", items: nodeIdSchema, minItems: 1, maxItems: 64 } },
      required: ["nodeIds"],
      additionalProperties: false,
    },
  },
  {
    name: "moveNodes",
    description: "Move multiple nodes on the active workbench to their own workbench coordinates position. If any item fails validation, nothing is applied.",
    parameters: {
      type: "object",
      properties: {
        moves: {
          type: "array",
          minItems: 1,
          maxItems: 64,
          items: {
            type: "object",
            properties: { nodeId: nodeIdSchema, position: positionSchema },
            required: ["nodeId", "position"],
            additionalProperties: false,
          },
        },
      },
      required: ["moves"],
      additionalProperties: false,
    },
  },
  {
    name: "renameNodes",
    description: "Rename the display labels of multiple nodes on the active workbench. If any item fails validation, nothing is applied.",
    parameters: {
      type: "object",
      properties: {
        renames: {
          type: "array",
          minItems: 1,
          maxItems: 64,
          items: {
            type: "object",
            properties: { nodeId: nodeIdSchema, label: { type: "string", minLength: 1, maxLength: 200 } },
            required: ["nodeId", "label"],
            additionalProperties: false,
          },
        },
      },
      required: ["renames"],
      additionalProperties: false,
    },
  },
  {
    name: "connectNodes",
    description: "Connect output ports sourceHandle to input ports targetHandle on the active workbench, multiple connections per call. Confirm nodes and ports first via the ports field of getCanvasNodes. Workbench and node connection rules apply; if any item fails validation, nothing is applied.",
    parameters: {
      type: "object",
      properties: {
        connections: {
          type: "array",
          minItems: 1,
          maxItems: 64,
          items: {
            type: "object",
            properties: {
              source: nodeIdSchema,
              sourceHandle: { type: "string", minLength: 1 },
              target: nodeIdSchema,
              targetHandle: { type: "string", minLength: 1 },
            },
            required: ["source", "sourceHandle", "target", "targetHandle"],
            additionalProperties: false,
          },
        },
      },
      required: ["connections"],
      additionalProperties: false,
    },
  },
  {
    name: "deleteEdges",
    description: "Delete edges by edgeIds from the active workbench. If any item fails validation, nothing is applied.",
    parameters: {
      type: "object",
      properties: { edgeIds: { type: "array", items: nodeIdSchema, minItems: 1, maxItems: 64 } },
      required: ["edgeIds"],
      additionalProperties: false,
    },
  },
  {
    name: "selectNodes",
    description: "Select the nodes in nodeIds on the active workbench; pass an empty array to clear the selection.",
    parameters: {
      type: "object",
      properties: { nodeIds: { type: "array", items: nodeIdSchema } },
      required: ["nodeIds"],
      additionalProperties: false,
    },
  },
  {
    name: "arrangeCanvas",
    description: "Auto-arrange all top-level nodes of the active workbench left to right by actual size and edges, then fit the view. Child nodes keep relative positions; content, edges, and selection are unchanged and no generation is triggered. Returns arrangedCount, up to 100 arrangedNodeIds, truncated, and viewport; truncated only shortens the ID receipt. Refuses when node sizes are not ready or a node is immovable. Use only to arrange the whole workbench; use moveNodes for local adjustments and fitCanvas just to view.",
    parameters: { type: "object", properties: {}, additionalProperties: false },
  },
  {
    name: "fitCanvas",
    description: "Fit the active workbench viewport to the nodes in nodeIds, or all nodes if omitted. Returns fitted, viewport, and nodeCount; with nodeIds also up to 100 nodeIds and truncated, which only affects the receipt.",
    parameters: {
      type: "object",
      properties: { nodeIds: { type: "array", items: nodeIdSchema } },
      additionalProperties: false,
    },
  },
  {
    name: "nodeTools",
    description: "Call a registered node:functionName on an active-workbench node. First read the function's full parameters with getNodeTools, then fill args per that schema. New nodes can be queried and called in the same turn. Never edit workbench JSON in place of node functions. The return value depends on the function; the 64 KiB limit of the five workbench read tools does not apply here.",
    parameters: {
      type: "object",
      properties: {
        nodeId: nodeIdSchema,
        name: { type: "string", pattern: "^node:[a-z][a-zA-Z0-9]{0,63}$" },
        args: { type: "object" },
      },
      required: ["nodeId", "name", "args"],
      additionalProperties: false,
    },
    validate(args) {
      if (!isStringInRange(args.nodeId, 1, 256)) throw new Error("nodeId 无效");
      if (typeof args.name !== "string" || !/^node:[a-z][a-zA-Z0-9]{0,63}$/.test(args.name)) throw new Error("节点函数名称无效");
      if (!args.args || typeof args.args !== "object" || Array.isArray(args.args)) throw new Error("节点函数 args 必须是对象");
    },
  },
];

function validateConfig(config: Record<string, unknown>) {
  if (Object.keys(config).length) throw new Error("工作台操作工具没有配置项");
  return {};
}

const plugin: ToolPluginV2 = {
  validateConfig,
  createTools({ config }) {
    validateConfig(config);
    return canvasOperations.map(operation => ({
      name: operation.name,
      description: operation.description,
      parameters: operation.parameters,
      async execute(args, signal) {
        signal.throwIfAborted();
        const allowedKeys = Object.keys((operation.parameters.properties ?? {}) as Record<string, unknown>);
        for (const key of Object.keys(args)) {
          if (!allowedKeys.includes(key)) throw new Error(`${operation.name} 不接受字段 ${key}`);
        }
        operation.validate?.(args);
        const result = await call("service", { service: "canvas", action: operation.name, args: args as JsonSchema }, signal);
        return { content: [{ type: "text", text: JSON.stringify(result ?? null) }], details: result ?? null };
      },
    }));
  },
};

export default plugin;
