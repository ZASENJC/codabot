import { computed } from "vue";
import { paneNarrowWidth, type PaneContext } from "@coda/contracts/pane";
import { appMode } from "@/lib/appMode";
import { layoutGeometry, viewportSize, type PaneModule } from "@/lib/moduleLayout";
import { narrowScreen } from "@/lib/viewport";

// 各模块宿主接口的分区上下文（docs/moduleSplitDesign.md MS-D7）：分屏时按模块所在分区，否则按视口。

export function paneSize(module: PaneModule) {
  const frame = layoutGeometry.value?.panes.get(module);
  return frame ? { width: frame.width, height: frame.height } : viewportSize.value;
}

export function paneOrigin(module: PaneModule) {
  const frame = layoutGeometry.value?.panes.get(module);
  return frame ? { left: frame.left, top: frame.top } : { left: 0, top: 0 };
}

// 在屏上：是当前入口，或在分屏的某个可见分区里（最大化时被隐藏的分区不算）。
export function paneVisible(module: PaneModule) {
  return appMode.value === module || Boolean(layoutGeometry.value?.panes.has(module));
}

export function paneNarrow(module: PaneModule) {
  const frame = layoutGeometry.value?.panes.get(module);
  return frame ? frame.width <= paneNarrowWidth : narrowScreen.value;
}

export function paneContext(module: PaneModule): PaneContext {
  return {
    isActive: () => appMode.value === module,
    isVisible: () => paneVisible(module),
    size: () => paneSize(module),
    origin: () => paneOrigin(module),
    narrow: () => paneNarrow(module),
  };
}

// 宿主接口里的 narrowScreen：分屏时按分区宽度判断，模块里依赖它的窄布局随分区切换。
export function paneNarrowScreen(module: PaneModule) {
  return computed(() => paneNarrow(module));
}
