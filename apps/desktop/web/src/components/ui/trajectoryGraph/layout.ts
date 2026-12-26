import type { Component } from "vue";
import { IconAtom, IconFileText, IconPencil, IconSearch, IconTerminal2, IconTool, IconUsersGroup } from "@tabler/icons-vue";
import type { TrajectoryLane, TrajectoryStep, TrajectoryStepStatus } from "./types";

// 把步骤排成行：动作由图标表示，连续读写同类文件并成一行，同一文件的连续几步并成一项；子代理单独成块。

/** 运行中只露出末尾几行，更早的收进上方的图标计数。 */
export const tailRowCount = 3;
/** 不到这个用时的步骤不标用时，悬停时可见。 */
const notableDurationMs = 3000;

export type StepRef = { step: TrajectoryStep; index: number };
export type StepDiff = { added: number; removed: number };

/** 行里能单独点开的一项。 */
export type StepEntry = {
  key: string;
  refs: StepRef[];
  icon: Component;
  /** 图标说不清的动作才写出来（如「获取网页」）。 */
  verb: string;
  name: string;
  /** 文件所在目录，只在这一行只有一个文件时显示。 */
  folder: string;
  /** 读写的文件（可带行号），页面据此直接打开；不是文件时为空。 */
  path: string;
  mono: boolean;
  status: TrajectoryStepStatus;
  diff?: StepDiff;
  duration: string;
  hint: string;
  expandable: boolean;
};

export type StepRow = { key: string; lane: TrajectoryLane; icon: Component; status: TrajectoryStepStatus; entries: StepEntry[] };

export type StepSegment =
  | { kind: "rows"; key: string; rows: StepRow[] }
  | { kind: "agents"; key: string; refs: StepRef[] };

export type TallyItem = { key: TrajectoryLane; icon: Component; label: string; count: number; live: boolean; diff?: StepDiff };

const laneIcons: Record<TrajectoryLane, Component> = {
  thinking: IconAtom,
  explore: IconFileText,
  search: IconSearch,
  edit: IconPencil,
  execute: IconTerminal2,
  delegate: IconTool,
};

const tallyLanes = ["explore", "search", "edit", "execute", "delegate"] as const;
const tallyLabels: Record<(typeof tallyLanes)[number], string> = {
  explore: "读取",
  search: "搜索",
  edit: "修改",
  execute: "运行",
  delegate: "其他",
};

// 图标已经说明的动作不再写文字。
const impliedVerbs = new Set(["思考", "读取", "查看", "列出", "搜索", "查找", "搜索网页", "获取网页", "修改", "编辑", "写入", "运行", "任务清单", "当前状态", "提问"]);

const verbTable: Record<string, string> = {
  写: "写入",
  读取网页: "获取网页",
  读取文稿: "读取",
  查看目录: "查看",
  列出目录: "列出",
  调用子代理: "子代理",
  检索学术信源: "学术检索",
  检索工作区: "工作区",
  "检索 Zotero": "Zotero",
  提交修改建议: "修改建议",
  运行绘图脚本: "绘图脚本",
  沉淀知识卡: "知识沉淀",
};

function verbOf(step: TrajectoryStep): string {
  const plain = step.label.trim().replace(/^正在/, "").replace(/^([^了]{1,6})了(?!解)/, "$1");
  return verbTable[plain] ?? plain.replace(/(?:文件|代码|命令)$/, "");
}

function iconOf(step: TrajectoryStep): Component {
  if (step.icon) return step.icon;
  if (step.kind === "thinking") return IconAtom;
  return step.lane === "delegate" && verbOf(step) === "子代理" ? IconUsersGroup : laneIcons[step.lane] ?? IconTool;
}

/** 读写的目标是单个文件时拆成文件名与目录；`path` 不含行号，用来认出同一个文件。 */
function filePath(step: TrajectoryStep): { path: string; name: string; folder: string } | null {
  const target = step.target;
  if (!target || (step.lane !== "explore" && step.lane !== "edit") || step.targetMono === false || /\s/.test(target) || /^[a-z]+:\/\//i.test(target)) return null;
  const at = Math.max(target.lastIndexOf("/"), target.lastIndexOf("\\"));
  if (at >= target.length - 1) return null;
  if (at < 0 && !/\.\w+(?::\d+(?:-\d+)?)?$/.test(target)) return null;
  return { path: target.replace(/:\d+(?:-\d+)?$/, ""), name: target.slice(at + 1), folder: at > 0 ? target.slice(0, at) : "" };
}

function stepDurationMs(step: TrajectoryStep): number {
  if (step.durationMs !== undefined && step.durationMs > 0) return step.durationMs;
  if (step.startedAt !== undefined && step.endedAt !== undefined && step.endedAt > step.startedAt) return step.endedAt - step.startedAt;
  const match = /^(?:(\d+)\s*(?:m|分)\s*)?(?:(\d+(?:\.\d+)?)\s*(?:s|秒))?$/i.exec(step.duration?.trim() ?? "");
  return match ? Math.round((Number(match[1] ?? 0) * 60 + Number(match[2] ?? 0)) * 1000) : 0;
}

export function formatDuration(ms: number): string {
  const seconds = Math.round(ms / 1000);
  if (seconds < 60) return `${seconds} 秒`;
  const rest = seconds % 60;
  return rest ? `${Math.floor(seconds / 60)} 分 ${rest} 秒` : `${seconds / 60} 分`;
}

/** 折叠行上的总用时；子代理的用时在它自己的小块上，不计入。 */
export function totalDuration(steps: readonly TrajectoryStep[]): string {
  const ms = steps.reduce((sum, step) => sum + (step.agent ? 0 : stepDurationMs(step)), 0);
  return ms >= notableDurationMs ? formatDuration(ms) : "";
}

function sumDiff(refs: readonly StepRef[]): StepDiff | undefined {
  let added = 0;
  let removed = 0;
  for (const { step } of refs) {
    added += step.diff?.added ?? 0;
    removed += step.diff?.removed ?? 0;
  }
  return added || removed ? { added, removed } : undefined;
}

// 同一项里只要有一步还没完就按它显示；都完了看最后一步，前面失败、后面改对的不算失败。
function mergedStatus(statuses: readonly TrajectoryStepStatus[]): TrajectoryStepStatus {
  return statuses.find(status => status === "running" || status === "pending") ?? statuses.at(-1) ?? "done";
}

const statusWords: Partial<Record<TrajectoryStepStatus, string>> = { pending: "等待确认", error: "失败", interrupted: "已中断" };

function entryOf(refs: StepRef[], withFolder: boolean): StepEntry {
  const { step } = refs[0]!;
  const verb = verbOf(step);
  const file = filePath(step);
  const shown = step.target ? (impliedVerbs.has(verb) ? "" : verb) : "";
  const status = mergedStatus(refs.map(ref => ref.step.status));
  const ms = refs.reduce((sum, ref) => sum + stepDurationMs(ref.step), 0);
  const name = file ? (refs.length > 1 ? file.name.replace(/:\d+(?:-\d+)?$/, "") : file.name) : step.target || step.label.trim();
  return {
    key: step.key,
    refs,
    icon: iconOf(step),
    verb: shown,
    name,
    folder: withFolder ? file?.folder ?? "" : "",
    path: step.path || (file && step.target) || "",
    // 检索词、标题这类中文用正文字体。
    mono: Boolean(step.target) && step.kind !== "thinking" && step.targetMono !== false && (step.lane === "execute" || !/[\u3400-\u9fff]/.test(name)),
    status,
    diff: sumDiff(refs),
    duration: ms >= notableDurationMs ? formatDuration(ms) : "",
    hint: [
      [verb, step.hint || step.target].filter(Boolean).join(" "),
      refs.length > 1 ? `${refs.length} 次` : "",
      ms >= 1000 ? formatDuration(ms) : "",
      statusWords[status] ?? "",
    ].filter(Boolean).join(" · "),
    expandable: refs.some(ref => ref.step.expandable !== false),
  };
}

/** 能并进同一行的键：都是文件、动作由图标就能看懂、不在等确认。 */
function mergeKey(step: TrajectoryStep): string {
  return step.status !== "pending" && filePath(step) && impliedVerbs.has(verbOf(step)) ? step.lane : "";
}

function rowOf(refs: StepRef[]): StepRow {
  const { step } = refs[0]!;
  const groups = new Map<string, StepRef[]>();
  for (const ref of refs) {
    const key = filePath(ref.step)?.path ?? ref.step.key;
    const group = groups.get(key);
    if (group) group.push(ref);
    else groups.set(key, [ref]);
  }
  const entries = [...groups.values()].map(group => entryOf(group, groups.size === 1));
  // 同名文件带上一级目录才分得清（mod.rs、index.ts 这类）。
  for (const entry of entries) {
    if (entries.length < 2 || !entries.some(other => other !== entry && other.name === entry.name)) continue;
    const parent = filePath(entry.refs[0]!.step)?.folder.split(/[/\\]/).at(-1);
    if (parent) entry.verb = `${parent}/`;
  }
  return { key: step.key, lane: step.lane, icon: entries[0]!.icon, status: mergedStatus(entries.map(entry => entry.status)), entries };
}

export function buildSegments(steps: readonly TrajectoryStep[]): StepSegment[] {
  const segments: StepSegment[] = [];
  let pending: StepRef[] = [];
  let pendingKey = "";
  const flush = () => {
    if (!pending.length) return;
    const row = rowOf(pending);
    const last = segments.at(-1);
    if (last?.kind === "rows") last.rows.push(row);
    else segments.push({ kind: "rows", key: `rows:${row.key}`, rows: [row] });
    pending = [];
  };
  steps.forEach((step, index) => {
    const ref = { step, index };
    if (step.agent) {
      flush();
      const last = segments.at(-1);
      if (last?.kind === "agents") last.refs.push(ref);
      else segments.push({ kind: "agents", key: `agents:${step.key}`, refs: [ref] });
      return;
    }
    const key = mergeKey(step);
    if (!key || key !== pendingKey) flush();
    pending.push(ref);
    pendingKey = key;
  });
  flush();
  return segments;
}

/** 折叠行：每类动作一个图标加数量，次序固定；读写按文件数算，其余按次数算。 */
export function buildTally(steps: readonly TrajectoryStep[]): TallyItem[] {
  return tallyLanes.flatMap(lane => {
    const refs = steps.flatMap((step, index) => (step.lane === lane && step.kind !== "thinking" && !step.agent ? [{ step, index }] : []));
    if (!refs.length) return [];
    const icons = new Set(refs.map(ref => iconOf(ref.step)));
    return [{
      key: lane,
      icon: lane === "delegate" && icons.size === 1 ? [...icons][0]! : laneIcons[lane],
      label: tallyLabels[lane],
      count: lane === "explore" || lane === "edit" ? new Set(refs.map(ref => filePath(ref.step)?.path ?? ref.step.key)).size : refs.length,
      live: refs.some(ref => ref.step.status === "running"),
      diff: lane === "edit" ? sumDiff(refs) : undefined,
    }];
  });
}
