import type { TrajectoryLane } from "@coda/contracts/agent/toolCalls";

export type { TrajectoryLane };

export type TrajectoryStepStatus = "running" | "pending" | "done" | "error" | "interrupted";

export type TrajectoryStep = {
  /** 稳定键，用于列表渲染、展开态与动画追踪。 */
  key: string;
  /** 后端依据工具语义判定的真实轨道类别。 */
  lane: TrajectoryLane;
  /** 节点形态：thinking 为空心环，delegate 为双环，其余工具为实心圆点。 */
  kind: "thinking" | "tool";
  /** 当前执行状态。 */
  status: TrajectoryStepStatus;
  /** 动作标签或工具名（如「思考」「读取文件」「搜索代码」「运行命令」「子代理」）。 */
  label: string;
  /** 目标摘要（文件路径、命令、搜索词或思考摘要）。 */
  target?: string;
  /** 目标摘要是否使用等宽字体（路径/命令为 true，思考正文摘录为 false）。 */
  targetMono?: boolean;
  /** 文件变更增删统计。 */
  diff?: { added: number; removed: number };
  /** 单步真实耗时展示（如 `1.4 秒`）。 */
  duration?: string;
  /** 单步真实耗时毫秒数（可选，用于耗时占比微条与缩略轨瓶颈高亮；缺省时自动从 duration 文本解析）。 */
  durationMs?: number;
  /** 后端记录的开始时间戳（Unix ms），用于真实并行重叠判定。 */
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
  /** 顶部主标题（如「并行执行 3 项」「正在运行命令」「思考并执行了 6 个步骤」）。 */
  headline: string;
  /** 折叠态下标题右侧的单行摘要。 */
  detail?: string;
  detailMono?: boolean;
  /** 运行中显示的步骤计数（如 `4 步`）。 */
  stepCountLabel?: string;
  /** 工具步骤总数（为 0 时代表纯思考过程）。 */
  toolCount: number;
  /** 聚合耗时文本。 */
  duration?: string;
  /** 聚合增删行统计。 */
  diff?: { added: number; removed: number };
};
