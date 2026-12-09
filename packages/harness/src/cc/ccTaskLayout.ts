// 输入框上方子代理与后台任务状态槽的自适应布局计算：
// - 根据中栏容器高度与输入框占位（含长文、引用与冲突条）动态计算上方剩余预算；
// - 空间紧张时带滞回自动折叠实时多行状态槽为单行摘要条，保证对话区留出可读高度；
// - 展开的任务清单浮层按状态槽上方可用高度自适应上限，极矮视口下贴合容器顶边防裁切。

export interface TaskDockLayoutInput {
  containerTop: number;
  containerBottom: number;
  containerHeight: number;
  dockTop: number;
  dockBottom: number;
  hasActiveTasks: boolean;
  trayOpen: boolean;
  liveCollapsed: boolean;
  wasAutoCompact: boolean;
}

export interface TaskDockLayoutResult {
  autoCompact: boolean;
  liveMaxHeight: number;
  trayBottom: string;
  trayMaxHeight: number;
}

const trayGap = 6;
const topSafeGap = 8;
const idealTrayMaxHeight = 316;
const minTrayUsableHeight = 140;
const compactEnterBudget = 220;
const compactExitBudget = 264;
const minScrollPreserve = 120;

export function computeTaskDockLayout(input: TaskDockLayoutInput): TaskDockLayoutResult {
  const containerHeight = Math.max(0, input.containerHeight);
  const belowDock = Math.max(0, input.containerBottom - input.dockBottom);
  const budgetAboveComposer = Math.max(0, Math.floor(containerHeight - belowDock));

  let autoCompact = input.wasAutoCompact;
  if (input.hasActiveTasks && !input.trayOpen) {
    if (!autoCompact && budgetAboveComposer < compactEnterBudget) autoCompact = true;
    else if (autoCompact && budgetAboveComposer > compactExitBudget) autoCompact = false;
  } else if (!input.hasActiveTasks || budgetAboveComposer > compactExitBudget) {
    autoCompact = false;
  }

  const liveMaxHeight = Math.max(72, Math.min(220, budgetAboveComposer - minScrollPreserve));

  const availableAbove = Math.floor(input.dockTop - input.containerTop - topSafeGap - trayGap);
  const maxContainerTray = Math.max(88, Math.floor(containerHeight - topSafeGap * 2));

  if (availableAbove >= minTrayUsableHeight) {
    return {
      autoCompact,
      liveMaxHeight,
      trayBottom: `calc(100% + ${trayGap}px)`,
      trayMaxHeight: Math.min(idealTrayMaxHeight, availableAbove),
    };
  }

  const trayMaxHeight = Math.min(idealTrayMaxHeight, Math.min(minTrayUsableHeight, maxContainerTray));
  const drop = Math.max(0, trayMaxHeight - availableAbove);
  const bottomOffset = trayGap - drop;
  const trayBottom = bottomOffset >= 0 ? `calc(100% + ${bottomOffset}px)` : `calc(100% - ${-bottomOffset}px)`;

  return {
    autoCompact,
    liveMaxHeight,
    trayBottom,
    trayMaxHeight,
  };
}
