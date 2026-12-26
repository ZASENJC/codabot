import { computed } from "vue";
import {
  appShortcutCandidates,
  appShortcutHint,
  appShortcuts,
  appShortcutsOverlap,
  defaultAppShortcuts,
  resolveAppShortcuts,
  type AppShortcutId,
  type AppShortcuts,
  type AppShortcutSpec,
} from "@coda/contracts/appShortcuts";
import { getShortcutBindings } from "@coda/contracts/canvasShortcuts";
import { appMode, hasAvailableModules, isModuleAvailable, primaryEntries } from "@/lib/appMode";
import { dispatchMenuCommand } from "@/lib/menuCommand";
import { isSplit } from "@/lib/moduleLayout";
import { isDesktop, isLinuxWindow, isMobile, isWindowsWindow } from "@/lib/platform";
import { settings } from "@/stores/settings";

// 应用快捷键的唯一分发入口：目录与默认键位见 @coda/contracts/appShortcuts，主人改过的绑定存 settings.shortcuts（只存与默认不同的项）。
// 在 window 冒泡阶段识别，页面或编辑器已处理（defaultPrevented）的按键优先，命中后经菜单命令总线交给宿主组件或前台页面。
const specs = appShortcuts as readonly AppShortcutSpec[];

export const appShortcutBindings = computed<AppShortcuts>(() => resolveAppShortcuts(settings.value.shortcuts));

/** 当前宿主支持的命令：浏览器里（云端接力等）Ctrl+N、Ctrl+数字、Ctrl+B 等多被浏览器占用，通用命令只保留一级入口互切，模块命令照常。 */
export function isAppShortcutSupported(spec: Pick<AppShortcutSpec, "id" | "scope">) {
  return !isMobile && (isDesktop || spec.scope !== "global" || spec.id === "toggleRecentModule");
}

/**
 * 命令现在是否用得上：入口栏不足 N 个时「切换到第 N 个」、没有模块时入口互切都不算，模块命令要求模块已启用。
 * foreground 为 true 时另要求模块在前台（跨入口命令除外），用于按键匹配；冲突检查与设置页列表传 false。
 */
export function isAppShortcutAvailable(spec: Pick<AppShortcutSpec, "id" | "scope" | "anywhere">, foreground = true) {
  if (!isAppShortcutSupported(spec)) return false;
  if (spec.scope === "global") {
    // 分区命令只在分屏时匹配按键，不分屏时 F6 等照常交给页面。
    if (spec.id === "focusNextPane" || spec.id === "focusPrevPane" || spec.id === "closePane") return !foreground || isSplit.value;
    const entry = /^switchEntry(\d)$/.exec(spec.id);
    if (entry) return Number(entry[1]) <= primaryEntries.value.length;
    return spec.id !== "toggleRecentModule" || hasAvailableModules.value;
  }
  if (spec.scope === "bot") return !foreground || appMode.value === "bot";
  return isModuleAvailable(spec.scope) && (!foreground || spec.anywhere === true || appMode.value === spec.scope);
}

// 终端里不带其他修饰键的 Ctrl+字母等是控制字符，交给远端程序；富文本与代码编辑区里的 Ctrl/⌘ + B / I / U 留给加粗等格式。
const terminalControlKey = /^(?:Key[A-Z]|Digit\d|BracketLeft|BracketRight|Backslash|Slash|Minus|Space)$/;
function leftToFocus(binding: string, target: EventTarget | null) {
  const parts = binding.split("+");
  if (!(target instanceof Element) || parts.length !== 2) return false;
  if (target.closest(".xterm")) return parts[0] === "Ctrl" && terminalControlKey.test(parts[1]!);
  // 聊天输入框（x-sender .chat-area-wrap）虽是 contenteditable，但不做富文本加粗/斜体/下划线，不拦 ⌘/Ctrl+B 等应用快捷键。
  const editable = (target instanceof HTMLElement && target.isContentEditable && !target.closest(".chat-area-wrap")) || Boolean(target.closest(".cm-editor"));
  return editable && (parts[0] === "Ctrl" || parts[0] === "Meta") && /^Key[BIU]$/.test(parts[1]!);
}

// Windows / Linux 的 AltGr 会报成 Ctrl+Alt，用来打 @、€ 等字符，不能当快捷键吞掉；macOS 的 Option 照常算 Alt。
const altGraphTypes = !/mac/i.test(navigator.platform);

/** 按键对应当前生效的哪条命令；输入法组字、AltGr 打字符与终端、编辑区自己的组合键不算。终端据此把应用快捷键放行给宿主。 */
export function matchAppShortcut(event: KeyboardEvent): AppShortcutSpec | undefined {
  if (event.isComposing || (event.keyCode === 229 && !event.metaKey && !event.ctrlKey) || (altGraphTypes && event.getModifierState?.("AltGraph"))) return;
  if (event.key === "Control" || event.key === "Shift" || event.key === "Alt" || event.key === "Meta") return;
  const bindings = appShortcutBindings.value;
  for (const binding of appShortcutCandidates(event)) {
    const spec = specs.find(item => isAppShortcutAvailable(item) && getShortcutBindings(bindings[item.id as AppShortcutId]).includes(binding));
    if (spec) return leftToFocus(binding, event.target) ? undefined : spec;
  }
}

/** 交互卡片等局部容器阻断单键画布快捷键，但放行已命中的全局与模块应用快捷键（如 ⌘N、⌘K、⌘B、⌘,）。 */
export function stopPropagationUnlessAppShortcut(event: KeyboardEvent) {
  if (!matchAppShortcut(event)) event.stopPropagation();
}

function onKeydown(event: KeyboardEvent) {
  const spec = event.defaultPrevented ? undefined : matchAppShortcut(event);
  if (spec) {
    // 新手引导期间照样取消浏览器默认行为，命令总线只放行字体大小。
    event.preventDefault();
    if (!event.repeat || spec.repeat) dispatchMenuCommand(spec.id as AppShortcutId);
    return;
  }
  // WebView 自带的页面缩放一律取消，字体大小只经上面的命令调整。
  if ((event.ctrlKey || event.metaKey) && !event.altKey && ["=", "+", "-", "0"].includes(event.key)) event.preventDefault();
  else if ((isWindowsWindow || isLinuxWindow) && !event.defaultPrevented && isWebViewBrowserKey(event)) event.preventDefault();
}

// Windows WebView2 与 Linux WebKitGTK 自带的浏览器快捷键：页面内查找（Ctrl+F、F3、Ctrl+G）、打印（Ctrl+P）、光标浏览（F7）、
// 前进后退（Alt+←/→ 与键盘上的浏览器键）不属于应用，页面没处理时一律取消。Ctrl+R / F5 重新载入保留，与 macOS 菜单的 ⌘R 一致。
function isWebViewBrowserKey(event: KeyboardEvent) {
  const ctrlOnly = event.ctrlKey && !event.altKey && !event.metaKey;
  if (ctrlOnly && ["f", "g", "p"].includes(event.key.toLowerCase())) return true;
  if (event.key === "F3" || event.key === "F7") return !event.ctrlKey && !event.altKey && !event.metaKey;
  if (event.altKey && !event.ctrlKey && !event.metaKey && (event.key === "ArrowLeft" || event.key === "ArrowRight")) return true;
  return ["BrowserBack", "BrowserForward", "BrowserSearch", "BrowserHome"].includes(event.key);
}

export function installAppShortcuts() {
  window.addEventListener("keydown", onKeydown);
  return () => window.removeEventListener("keydown", onKeydown);
}

/** 提示文字里的当前快捷键（如 ⇧⌘B / Ctrl+Shift+B），未绑定或当前宿主不支持为空串；随设置实时变化。 */
export function appShortcutHintFor(id: AppShortcutId) {
  const spec = specs.find(item => item.id === id);
  return spec && isAppShortcutSupported(spec) ? appShortcutHint(appShortcutBindings.value[id]) : "";
}

/** 与哪条用得上的命令重复；隐藏的命令（未启用模块、入口栏没有的第 N 个入口）不算，它们的默认键会给主人改过的键让位（见 resolveAppShortcuts）。 */
export function appShortcutConflict(id: AppShortcutId, binding: string): AppShortcutSpec | undefined {
  const spec = specs.find(item => item.id === id)!;
  const wanted = getShortcutBindings(binding);
  return specs.find(other => other.id !== id
    && isAppShortcutAvailable(other, false)
    && appShortcutsOverlap(spec, other)
    && getShortcutBindings(appShortcutBindings.value[other.id as AppShortcutId]).some(value => wanted.includes(value)));
}

function savedOverrides() {
  const raw = settings.value.shortcuts;
  return raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
}

/** 保存一条命令的绑定；与默认相同即删掉覆盖项，空串表示不绑定。 */
export function setAppShortcut(id: AppShortcutId, binding: string) {
  const next = { ...savedOverrides() };
  if (binding === defaultAppShortcuts[id]) delete next[id];
  else next[id] = binding;
  settings.value = { ...settings.value, shortcuts: next };
}

export function resetAppShortcuts(ids: readonly AppShortcutId[]) {
  const next = { ...savedOverrides() };
  for (const id of ids) delete next[id];
  settings.value = { ...settings.value, shortcuts: next };
}
