import type { TrajectoryLane } from "./types";

const validLanes = new Set<string>(["thinking", "explore", "search", "edit", "execute", "delegate"]);

export function normalizeTrajectoryLane(raw?: string | null): TrajectoryLane | undefined {
  if (typeof raw === "string" && validLanes.has(raw)) {
    return raw as TrajectoryLane;
  }
  return undefined;
}

function readAction(args: unknown): string {
  if (!args || typeof args !== "object" || Array.isArray(args)) return "";
  const action = (args as Record<string, unknown>).action;
  return typeof action === "string" ? action.trim().toLowerCase() : "";
}

/**
 * 优先使用后端下发的真实 `lane`；仅在读取升级前旧历史会话（缺少 `lane` 字段）时按相同语义规则兜底推断。
 */
export function resolveToolLane(
  tool: { name?: string; kind?: string; lane?: string; args?: unknown; diffs?: unknown[] },
): TrajectoryLane {
  const explicit = normalizeTrajectoryLane(tool.lane);
  if (explicit) return explicit;

  const rawName = (tool.name ?? "").trim();
  const afterDunder = rawName.includes("__") ? rawName.slice(rawName.lastIndexOf("__") + 2) : rawName;
  const leaf = (afterDunder.split(/[:/.]/).pop() ?? afterDunder).toLowerCase();
  const action = readAction(tool.args);

  if (
    leaf === "subagent" || leaf === "subagent_fork" || leaf === "invoke_subagent"
    || leaf === "define_subagent" || leaf === "manage_subagents" || leaf === "send_message"
    || leaf === "swarm" || leaf === "run_workflow" || leaf === "task" || leaf === "agent"
  ) {
    return "delegate";
  }
  if (Array.isArray(tool.diffs) && tool.diffs.length > 0) return "edit";

  if (tool.kind === "execute") return "execute";
  if (tool.kind === "edit" || tool.kind === "delete" || tool.kind === "move") return "edit";
  if (tool.kind === "search" || tool.kind === "fetch") return "search";
  if (tool.kind === "read") return "explore";

  switch (leaf) {
    case "literaturesearch":
    case "literaturefeed":
    case "zoterolibrary":
    case "grep":
    case "glob":
    case "find":
    case "search":
    case "search_web":
    case "websearch":
    case "web_search":
    case "webfetch":
    case "web_fetch":
    case "fetch":
    case "search_marketplace":
    case "bilieyes":
      return "search";
    case "scienceknowledge":
      if (action === "search" || action === "list") return "search";
      if (action === "savecard" || action === "importpaper") return "edit";
      return "explore";
    case "sciencemanuscript":
      if (action === "create" || action === "proposeedit") return "edit";
      return "explore";
    case "runsciencefigure":
      if (action === "list" || action === "inspect") return "explore";
      return "execute";
    case "scienceocrworkflow":
      if (action === "run" || action === "export") return "execute";
      return "explore";
    case "listscienceprojects":
    case "read":
    case "read_file":
    case "list":
    case "ls":
    case "list_dir":
    case "list_resources":
    case "read_resource":
    case "notebookread":
    case "inspect":
    case "view":
      return "explore";
    case "createscienceproject":
    case "edit":
    case "edit_file":
    case "write":
    case "write_file":
    case "multiedit":
    case "multi_edit":
    case "notebookedit":
    case "notebook_edit":
    case "delete":
    case "remove":
    case "move":
    case "apply_patch":
      return "edit";
    case "files":
      if (["write", "edit", "delete", "remove", "rename", "mkdir", "copy", "move"].includes(action)) return "edit";
      if (["search", "grep", "find", "glob"].includes(action)) return "search";
      return "explore";
    case "bash":
    case "shell":
    case "run_command":
    case "terminal":
    case "exec":
    case "ffmpeg":
    case "job_list":
    case "job_output":
    case "job_kill":
    case "manage_task":
    case "schedule":
      return "execute";
    case "memory":
    case "othermemory":
      if (["save", "write", "update", "delete", "forget", "pin", "unpin", "archive", "consolidate"].includes(action)) return "edit";
      return "search";
    default:
      if (leaf.startsWith("vps")) {
        if (leaf.includes("terminal") || leaf.includes("exec") || leaf.includes("run") || leaf.includes("command") || leaf.includes("build")) return "execute";
        if (leaf.includes("write") || leaf.includes("edit") || leaf.includes("sync") || leaf.includes("upload") || leaf.includes("delete") || leaf.includes("mkdir")) return "edit";
        if (leaf.includes("read") || leaf.includes("list") || leaf.includes("stat") || leaf.includes("info") || leaf.includes("status")) return "explore";
      } else if (leaf.startsWith("workspace")) {
        if (leaf.includes("search")) return "search";
        if (leaf.includes("create") || leaf.includes("update") || leaf.includes("delete") || leaf.includes("move") || leaf.includes("merge") || leaf.includes("submit") || leaf.includes("publish") || leaf.includes("deploy") || leaf.includes("write")) return "edit";
        if (leaf.includes("list") || leaf.includes("get") || leaf.includes("read") || leaf.includes("preflight")) return "explore";
      }
      return "delegate";
  }
}
