import type { Component } from "vue";
import type { TrajectoryLane } from "@coda/contracts/agent/toolCalls";

export type { TrajectoryLane };

export type TrajectoryStepStatus = "running" | "pending" | "done" | "error" | "interrupted";

/** 子代理：有它的步骤不进步骤列表，在原位显示成独立小块。 */
export type TrajectoryAgent = {
  /** 任务标题或角色名。 */
  name: string;
  /** 子代理类型（如 `Explore`），放在悬停提示里。 */
  type?: string;
  status: "running" | "waiting" | "done" | "error" | "stopped";
  /** 运行中的当前动作。 */
  activity?: string;
  /** 返回结果的首行。 */
  result?: string;
  /** 已执行的工具步数。 */
  steps?: number;
  /** 用时文字。 */
  elapsed?: string;
};

export type TrajectoryStep = {
  /** 稳定键，用于列表渲染、展开态与动画追踪。 */
  key: string;
  /** 后端依据工具语义判定的真实类别，决定图标与折叠行里归到哪一项。 */
  lane: TrajectoryLane;
  kind: "thinking" | "tool";
  /** 当前执行状态。 */
  status: TrajectoryStepStatus;
  /** 动作标签或工具名（如「思考」「读取文件」「搜索代码」「运行命令」「子代理」）。 */
  label: string;
  /** 目标摘要（文件路径、命令、搜索词或思考摘要）。 */
  target?: string;
  /** 目标摘要是否使用等宽字体（路径/命令为 true，说明文字与思考摘录为 false）。 */
  targetMono?: boolean;
  /** 这一步读写的文件：没有缩短的路径，可带行号；`target` 就是路径时可省略。 */
  path?: string;
  /** 悬停提示里的完整内容（如说明文字背后的整条命令），缺省用 `target`。 */
  hint?: string;
  /** 比类别图标更贴切的图标（网页、浏览器、任务清单等），缺省按 `lane` 取。 */
  icon?: Component;
  /** 这一步是子代理时的状态。 */
  agent?: TrajectoryAgent;
  /** 文件变更增删统计。 */
  diff?: { added: number; removed: number };
  /** 单步真实耗时展示（如 `1.4 秒`）。 */
  duration?: string;
  /** 单步真实耗时毫秒数；缺省时按起止时间或 duration 文本推算。 */
  durationMs?: number;
  /** 后端记录的开始时间戳（Unix ms）。 */
  startedAt?: number;
  /** 后端记录的结束时间戳（Unix ms）。 */
  endedAt?: number;
  /** 是否允许点击该行展开详情，缺省为 true。 */
  expandable?: boolean;
};

export type TrajectorySummary = {
  status: "running" | "error" | "done";
  /** 标题滚动切换的唯一键。 */
  tickerKey: string;
  /** 一句话概括（如「正在运行命令」「思考并执行了 6 个步骤」），供读屏使用；屏幕上由图标与数量表示。 */
  headline: string;
  detail?: string;
  detailMono?: boolean;
  stepCountLabel?: string;
  /** 工具步骤总数（为 0 时代表纯思考过程）。 */
  toolCount: number;
  /** 聚合耗时文本。 */
  duration?: string;
  /** 聚合增删行统计。 */
  diff?: { added: number; removed: number };
};
