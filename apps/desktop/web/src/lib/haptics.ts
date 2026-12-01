import { isMobile } from "./platform";

// 安卓触感反馈：原生壳注入 window.codaNative.haptic（apps/desktop/mobile/tauriPlugin/src/main/kotlin/com/coda/mobile/tauri/mobilePlugin.kt），
// 遵循系统“触摸反馈”开关；浏览器与桌面没有这个桥接，调用直接忽略。系统返回由原生自行反馈。
type HapticKind = "tap" | "back" | "long";
const bridge = isMobile ? (window as Window & { codaNative?: { haptic?: (kind: HapticKind) => void } }).codaNative : undefined;

// 用户真实点到的可交互元素才反馈；程序触发的 click（如系统返回时代点关闭按钮）不重复反馈。
const interactive = [
  "button", "a[href]", "summary", "input[type='checkbox']", "[role='button']", "[role='radio']", "[role='switch']", "[role='checkbox']", "[role='menuitem']", "[role='option']",
  "[role='tab']", ".checkBox", ".selectTrigger", ".selectOption", ".dropdownItem",
  ".el-switch", ".el-checkbox", ".el-radio", ".el-select__wrapper", ".el-dropdown-menu__item", ".el-select-dropdown__item",
].join(",");
// 点在遮罩本身上（不是里面的内容）会收起浮窗，同样算一次点按：设置卡片、底部弹层、确认框、图片预览与手机模型面板。
const scrims = ".mobileSheetLayer, .modalDialogOverlay, .imageLightbox, .el-overlay-message-box, .mobileModelSplitOverlay";
let lastAt = 0;

export function haptic(kind: HapticKind = "tap") {
  // 一次点按可能派发多次 click（如 label 带动内部 input），40ms 内只反馈一次；原生侧另有限频。
  const now = performance.now();
  if (!bridge?.haptic || now - lastAt < 40) return;
  lastAt = now;
  try { bridge.haptic(kind); } catch { /* 桥接不可用时不影响点击本身。 */ }
}

function onClick(event: MouseEvent) {
  if (!event.isTrusted || !(event.target instanceof Element)) return;
  if (event.target.matches(scrims)) return haptic("tap");
  const target = event.target.closest(interactive);
  if (!target || target.matches(":disabled, [aria-disabled='true'], .is-disabled, .isDisabled, .disabled")) return;
  haptic("tap");
}

if (bridge?.haptic) document.addEventListener("click", onClick, { capture: true, passive: true });
