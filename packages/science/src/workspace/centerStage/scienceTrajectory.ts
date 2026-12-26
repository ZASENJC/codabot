import type { TrajectoryLane } from "@coda/contracts/agent/toolCalls";
import type { ScienceChatMessage, ScienceMessagePart, ScienceToolCall } from "../../api";

export type ScienceTrajectoryStep = {
  key: string;
  lane: TrajectoryLane;
  kind: "thinking" | "tool";
  status: "running" | "pending" | "done" | "error" | "interrupted";
  label: string;
  target?: string;
  targetMono?: boolean;
  duration?: string;
  durationMs?: number;
  startedAt?: number;
  endedAt?: number;
};

export type ScienceTrajectorySummary = {
  status: "running" | "error" | "done";
  tickerKey: string;
  headline: string;
  detail?: string;
  detailMono?: boolean;
  stepCountLabel?: string;
  toolCount: number;
  duration?: string;
};

export type ScienceProcessItem =
  | {
    kind: "thinking";
    key: string;
    content: string;
    live: boolean;
    startedAt?: number;
    durationMs?: number;
    snippet: string;
    lineIndex: number;
  }
  | {
    kind: "tool";
    key: string;
    tool: ScienceToolCall;
    label: string;
    target: string;
  };

export type ScienceVisibleBlock =
  | {
    kind: "process";
    key: string;
    items: ScienceProcessItem[];
    trajectorySteps: ScienceTrajectoryStep[];
    trajectorySummary: ScienceTrajectorySummary;
  }
  | { kind: "text"; key: string; content: string; streaming: boolean }
  | { kind: "approval"; key: string; tool: ScienceToolCall }
  | { kind: "imageGen"; key: string; tool: ScienceToolCall };

const validLanes = new Set<string>(["thinking", "explore", "search", "edit", "execute", "delegate"]);

function readArg(args: unknown, keys: readonly string[]): string {
  if (!args || typeof args !== "object" || Array.isArray(args)) return "";
  const rec = args as Record<string, unknown>;
  for (const key of keys) {
    const val = rec[key];
    if (typeof val === "string") {
      const cleaned = val.replace(/\s+/g, " ").trim();
      if (cleaned) return cleaned;
    }
  }
  return "";
}

function formatDurationMs(ms?: number): string {
  if (typeof ms !== "number" || !Number.isFinite(ms) || ms < 100) return "";
  const seconds = ms / 1000;
  if (seconds < 60) return `${seconds.toFixed(1)} 秒`;
  const minutes = Math.floor(seconds / 60);
  const rest = Math.round(seconds % 60);
  return rest ? `${minutes} 分 ${rest} 秒` : `${minutes} 分`;
}

function extractThinkingSnippet(raw: string): { lineIndex: number; text: string } | null {
  if (!raw) return null;
  const lines = raw
    .split(/\r?\n/)
    .map(line =>
      line
        .trim()
        .replace(/^#{1,6}\s+/, "")
        .replace(/^[-*+]\s+/, "")
        .replace(/^\d+[.)]\s+/, "")
        .replace(/[*_`~]+/g, "")
        .replace(/\s+/g, " ")
        .trim(),
    )
    .filter(Boolean);
  if (!lines.length) return null;
  let pickedIndex = lines.length - 1;
  if (lines[pickedIndex]!.length < 4 && lines.length >= 2) {
    pickedIndex = lines.length - 2;
  }
  const picked = lines[pickedIndex]!;
  return { lineIndex: pickedIndex, text: picked.length > 72 ? `${picked.slice(0, 72)}…` : picked };
}

export function isActiveScienceImageGenTool(tool: ScienceToolCall): boolean {
  if (tool.status !== "running") return false;
  if (tool.name === "generateImage") return true;
  if (tool.name === "runScienceFigure") {
    const action = readArg(tool.args, ["action"]).toLowerCase();
    return action !== "inspect" && action !== "list";
  }
  return false;
}

export function resolveScienceToolLane(tool: ScienceToolCall): TrajectoryLane {
  if (typeof tool.lane === "string" && validLanes.has(tool.lane)) {
    return tool.lane as TrajectoryLane;
  }
  const name = tool.name.trim().toLowerCase();
  const action = readArg(tool.args, ["action"]).toLowerCase();
  if (name === "literaturesearch" || name === "literaturefeed" || name === "zoterolibrary") return "search";
  if (name === "scienceknowledge") {
    if (action === "search" || action === "list") return "search";
    if (action === "savecard" || action === "importpaper") return "edit";
    return "explore";
  }
  if (name === "sciencemanuscript") {
    if (action === "create" || action === "proposeedit") return "edit";
    return "explore";
  }
  if (name === "runsciencefigure") {
    return action === "list" || action === "inspect" ? "explore" : "execute";
  }
  if (name === "scienceocrworkflow") {
    return action === "run" || action === "export" ? "execute" : "explore";
  }
  if (name === "memory") {
    return ["save", "write", "update", "delete", "forget", "pin", "unpin", "archive"].includes(action) ? "edit" : "search";
  }
  return "delegate";
}

export function scienceToolMeta(tool: ScienceToolCall): { label: string; runningLabel: string; target: string } {
  const action = readArg(tool.args, ["action"]).toLowerCase();
  switch (tool.name) {
    case "literatureSearch":
      return {
        label: "检索学术信源",
        runningLabel: "正在检索学术信源",
        target: readArg(tool.args, ["query", "doi", "targetWorkId", "author", "journal", "category"]),
      };
    case "literatureFeed":
      return {
        label: action === "listsubscriptions" ? "查看订阅列表" : "拉取文献订阅",
        runningLabel: action === "listsubscriptions" ? "正在查看订阅列表" : "正在拉取文献订阅",
        target: readArg(tool.args, ["query", "category", "journal", "subscriptionId"]),
      };
    case "zoteroLibrary":
      return {
        label: action === "collections" ? "列出 Zotero 分类" : action === "status" ? "检查 Zotero" : "检索 Zotero",
        runningLabel: "正在查询 Zotero",
        target: readArg(tool.args, ["query", "collectionKey"]),
      };
    case "scienceKnowledge":
      if (action === "search") {
        return { label: "检索工作区", runningLabel: "正在检索工作区", target: readArg(tool.args, ["query"]) };
      }
      if (action === "read") {
        return { label: "精读文献", runningLabel: "正在精读文献", target: readArg(tool.args, ["paperSlug", "relPath"]) };
      }
      if (action === "list") {
        return { label: "浏览工作区", runningLabel: "正在浏览工作区", target: readArg(tool.args, ["relPath"]) || "/" };
      }
      if (action === "savecard") {
        return { label: "沉淀知识卡", runningLabel: "正在沉淀知识卡", target: readArg(tool.args, ["title", "cardSlug"]) };
      }
      if (action === "importpaper") {
        return { label: "导入论文", runningLabel: "正在导入论文", target: readArg(tool.args, ["doi", "arxivId", "localPdfPath", "zoteroItemKey"]) };
      }
      return { label: "工作区知识", runningLabel: "正在访问工作区", target: readArg(tool.args, ["query", "paperSlug", "relPath"]) };
    case "scienceManuscript":
      if (action === "proposeedit") {
        return { label: "提交修改建议", runningLabel: "正在提交修改建议", target: readArg(tool.args, ["path"]) };
      }
      if (action === "create") {
        return { label: "新建文稿", runningLabel: "正在新建文稿", target: readArg(tool.args, ["path", "title"]) };
      }
      if (action === "listsuggestions") {
        return { label: "查看修改建议", runningLabel: "正在查看修改建议", target: readArg(tool.args, ["path"]) };
      }
      return { label: "读取文稿", runningLabel: "正在读取文稿", target: readArg(tool.args, ["path"]) };
    case "runScienceFigure":
      if (action === "inspect") {
        return { label: "检查图表快照", runningLabel: "正在检查图表快照", target: readArg(tool.args, ["figId", "version"]) };
      }
      if (action === "rollback") {
        return { label: "回滚图表版本", runningLabel: "正在回滚图表版本", target: readArg(tool.args, ["figId", "targetVersion"]) };
      }
      if (action === "list") {
        return { label: "列出科研图表", runningLabel: "正在列出科研图表", target: "" };
      }
      return { label: "运行绘图脚本", runningLabel: "正在运行绘图脚本", target: readArg(tool.args, ["title", "figId", "language"]) };
    case "scienceOcrWorkflow":
      if (action === "run") {
        return { label: "运行 OCR 审校", runningLabel: "正在运行 OCR 审校", target: readArg(tool.args, ["title", "paperSlug", "relativePath"]) };
      }
      if (action === "export") {
        return { label: "导出审校文稿", runningLabel: "正在导出审校文稿", target: readArg(tool.args, ["workflowId"]) };
      }
      return { label: "OCR 工作流", runningLabel: "正在查询 OCR 工作流", target: readArg(tool.args, ["workflowId", "paperSlug"]) };
    case "memory":
      if (["save", "write", "update", "delete", "forget", "pin", "unpin"].includes(action)) {
        return { label: "记录工作区记忆", runningLabel: "正在记录工作区记忆", target: readArg(tool.args, ["title", "query", "content"]).slice(0, 48) };
      }
      return { label: "检索工作区记忆", runningLabel: "正在检索工作区记忆", target: readArg(tool.args, ["query"]) };
    case "browser":
      return {
        label: action ? `网页浏览器 · ${action}` : "网页浏览器",
        runningLabel: action ? `正在使用浏览器 · ${action}` : "正在使用网页浏览器",
        target: readArg(tool.args, ["url", "query", "selector"]),
      };
    default:
      return {
        label: tool.name,
        runningLabel: `正在调用 ${tool.name}`,
        target: readArg(tool.args, ["query", "path", "title", "url"]),
      };
  }
}

function normalizedParts(msg: ScienceChatMessage): ScienceMessagePart[] {
  if (msg.parts?.length) return msg.parts;
  // 兼容旧版持久化会话（未保存交错 parts 字段时按既有字段顺序构造）。
  const synthetic: ScienceMessagePart[] = [];
  if (msg.thinking && msg.thinking.trim()) {
    synthetic.push({
      id: `${msg.id}:legacy:thinking`,
      type: "thinking",
      content: msg.thinking,
      durationMs: typeof msg.thinkingDuration === "number" ? Math.round(msg.thinkingDuration * 1000) : undefined,
      collapsed: msg.thinkingCollapsed ?? true,
    });
  }
  for (const tool of msg.tools ?? []) {
    synthetic.push({
      id: `${msg.id}:legacy:tool:${tool.id}`,
      type: "tool",
      tool,
      startedAt: tool.startedAt,
      durationMs: tool.durationMs,
    });
  }
  if (msg.content) {
    synthetic.push({
      id: `${msg.id}:legacy:text`,
      type: "text",
      content: msg.content,
    });
  }
  return synthetic;
}

function buildProcessSummary(items: readonly ScienceProcessItem[], trailingLive: boolean): ScienceTrajectorySummary {
  let thinkingCount = 0;
  let toolCount = 0;
  let totalMs = 0;
  let hasError = false;
  let runningCount = 0;
  let runningTool: Extract<ScienceProcessItem, { kind: "tool" }> | undefined;

  for (const item of items) {
    if (item.kind === "thinking") {
      thinkingCount += 1;
      if (item.live) runningCount += 1;
      if (typeof item.durationMs === "number" && item.durationMs > 0) totalMs += item.durationMs;
      continue;
    }
    toolCount += 1;
    if (item.tool.status === "running" || item.tool.status === "awaitingApproval") {
      runningCount += 1;
      runningTool = item;
    } else if (item.tool.status === "error" || item.tool.status === "interrupted") {
      hasError = true;
    }
    if (typeof item.tool.durationMs === "number" && item.tool.durationMs > 0) {
      totalMs += item.tool.durationMs;
    }
  }

  const duration = formatDurationMs(totalMs);

  if (runningTool) {
    const meta = scienceToolMeta(runningTool.tool);
    const parallel = runningCount >= 2;
    return {
      status: "running",
      tickerKey: parallel ? `parallel:${runningCount}:${toolCount}` : `tool:${runningTool.tool.id}`,
      headline: parallel ? `并行执行 ${runningCount} 项` : meta.runningLabel,
      detail: runningTool.target || undefined,
      detailMono: true,
      stepCountLabel: toolCount > 0 ? `${toolCount} 步` : undefined,
      toolCount,
      duration: duration || undefined,
    };
  }

  if (trailingLive) {
    const last = items.at(-1);
    if (last?.kind === "thinking") {
      return {
        status: "running",
        tickerKey: `thinking:${last.key}:${last.lineIndex}`,
        headline: "正在思考",
        detail: last.snippet || undefined,
        detailMono: false,
        stepCountLabel: toolCount > 0 ? `${toolCount} 步` : undefined,
        toolCount,
        duration: duration || undefined,
      };
    }
    const lastTool = last?.kind === "tool" ? last : undefined;
    return {
      status: "running",
      tickerKey: `thinking:after:${items.length}`,
      headline: "正在推演",
      detail: lastTool ? [lastTool.label, lastTool.target].filter(Boolean).join(" · ") : undefined,
      detailMono: true,
      stepCountLabel: toolCount > 0 ? `${toolCount} 步` : undefined,
      toolCount,
      duration: duration || undefined,
    };
  }

  const status: "error" | "done" = hasError ? "error" : "done";
  let headline: string;
  let detail: string | undefined;
  let detailMono = false;

  if (thinkingCount > 0 && toolCount > 0) {
    headline = `思考并执行了 ${toolCount} 个步骤`;
  } else if (toolCount > 0) {
    headline = `执行了 ${toolCount} 个步骤`;
    if (toolCount === 1) {
      const onlyTool = items.find((item): item is Extract<ScienceProcessItem, { kind: "tool" }> => item.kind === "tool");
      if (onlyTool) {
        detail = [onlyTool.label, onlyTool.target].filter(Boolean).join(" · ");
        detailMono = true;
      }
    }
  } else {
    headline = "已完成思考";
  }

  return {
    status,
    tickerKey: `${status}:${thinkingCount}:${toolCount}`,
    headline,
    detail,
    detailMono,
    toolCount,
    duration: duration || undefined,
  };
}

/**
 * 将 Science 单模型研讨消息拆分为有序展示块：
 * - 连续的思考分段与普通工具调用合并为一个步骤块（`process`）；
 * - 正文（`text`）、等待授权卡（`approval`）与活跃生图占位卡（`imageGen`）原位独立呈现。
 */
export function buildScienceVisibleBlocks(msg: ScienceChatMessage): ScienceVisibleBlock[] {
  const parts = normalizedParts(msg);
  const blocks: ScienceVisibleBlock[] = [];
  const messageStreaming = Boolean(msg.streaming && !msg.cancelled && !msg.error);
  let processBuffer: ScienceProcessItem[] = [];
  let processKeySeed = "";

  const flushProcess = (trailing: boolean) => {
    if (!processBuffer.length) return;
    const trailingLive = trailing && messageStreaming;
    const items = processBuffer;
    const trajectorySummary = buildProcessSummary(items, trailingLive);
    const trajectorySteps: ScienceTrajectoryStep[] = items.map(item => {
      if (item.kind === "thinking") {
        return {
          key: item.key,
          lane: "thinking",
          kind: "thinking",
          status: item.live ? "running" : "done",
          label: item.live ? "正在思考" : "思考",
          target: item.snippet || undefined,
          targetMono: false,
          duration: formatDurationMs(item.durationMs) || undefined,
          durationMs: item.durationMs,
          startedAt: item.startedAt,
          endedAt: item.startedAt !== undefined && item.durationMs !== undefined && !item.live
            ? item.startedAt + item.durationMs
            : undefined,
        };
      }
      const st = item.tool.status;
      const stepStatus = st === "running"
        ? "running"
        : st === "awaitingApproval"
          ? "pending"
          : st === "error"
            ? "error"
            : st === "interrupted"
              ? "interrupted"
              : "done";
      return {
        key: item.key,
        lane: resolveScienceToolLane(item.tool),
        kind: "tool",
        status: stepStatus,
        label: item.label,
        target: item.target || undefined,
        // 路径、DOI 与网址用等宽，检索词和标题用正文字体。
        targetMono: /^\S*[\\/.]\S*$/.test(item.target),
        duration: formatDurationMs(item.tool.durationMs) || undefined,
        durationMs: item.tool.durationMs,
        startedAt: item.tool.startedAt,
        endedAt: item.tool.startedAt !== undefined && item.tool.durationMs !== undefined && st !== "running"
          ? item.tool.startedAt + item.tool.durationMs
          : undefined,
      };
    });
    blocks.push({
      kind: "process",
      key: `${msg.id}:process:${processKeySeed}`,
      items,
      trajectorySteps,
      trajectorySummary,
    });
    processBuffer = [];
    processKeySeed = "";
  };

  parts.forEach((part, index) => {
    if (part.type === "thinking") {
      if (!part.content.trim()) return;
      if (!processKeySeed) processKeySeed = part.id;
      const snippet = extractThinkingSnippet(part.content);
      const live = messageStreaming && index === parts.length - 1;
      processBuffer.push({
        kind: "thinking",
        key: part.id,
        content: part.content,
        live,
        startedAt: part.startedAt,
        durationMs: part.durationMs,
        snippet: snippet?.text ?? "",
        lineIndex: snippet?.lineIndex ?? 0,
      });
      return;
    }

    if (part.type === "tool") {
      const tool = part.tool;
      // 等待授权卡与生图占位卡不能被折叠进步骤里，原位独立呈现。
      if (tool.status === "awaitingApproval" && tool.approval) {
        flushProcess(false);
        blocks.push({ kind: "approval", key: `${msg.id}:approval:${tool.id}`, tool });
        return;
      }
      if (isActiveScienceImageGenTool(tool)) {
        flushProcess(false);
        blocks.push({ kind: "imageGen", key: `${msg.id}:imggen:${tool.id}`, tool });
        return;
      }
      if (!processKeySeed) processKeySeed = part.id;
      const meta = scienceToolMeta(tool);
      processBuffer.push({
        kind: "tool",
        key: part.id,
        tool,
        label: meta.label,
        target: meta.target,
      });
      return;
    }

    if (part.type === "text" && part.content) {
      flushProcess(false);
      blocks.push({
        kind: "text",
        key: part.id,
        content: part.content,
        streaming: messageStreaming && index === parts.length - 1,
      });
    }
  });

  flushProcess(true);
  return blocks;
}
