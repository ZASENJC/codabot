import { getShortcutBindings, normalizeShortcut, shortcutFromEvent, shortcutLabel, type CanvasShortcutKeyEvent } from "./canvasShortcuts";
import type { PrimaryEntryId } from "./productModules";

// 应用快捷键目录（通用 + 各模块），默认键位对齐 Claude Desktop：⌘, 设置、⌘/ 快捷键一览、⌘N 新建、⌘K 搜索、⌘1… 切换一级入口、
// ⌘ = / - / 0 缩放，Harness 沿用其 Code 页的 ⌘⇧] / ⌘⇧[ 与 Ctrl+Tab 切换会话、⌘⇧D 变更面板、Ctrl+` 终端面板、⌘\ 收放右栏。
// 按键代号沿用画布快捷键写法（Meta+KeyK、Ctrl+Shift+BracketRight，多个用 " / " 隔开），默认值按平台在载入时确定。
// 宿主统一监听并按当前一级入口分发（apps/desktop/web/src/lib/appShortcuts.ts），模块只经宿主 useMenuCommand 接收命令，不自行监听这些按键。
const nav = (globalThis as { navigator?: { platform?: string; userAgent?: string } }).navigator;
const platform = nav?.platform ?? "";
const platformUa = `${platform} ${nav?.userAgent ?? ""}`;
const isMac = /mac/i.test(platform);
const isLinux = !isMac && !/mac|win|android|iphone|ipad|ipod/i.test(platformUa) && /linux|x11/i.test(platformUa);
const metaKeyLabel = isMac ? "⌘" : isLinux ? "Super" : "Win";
const mod = isMac ? "Meta" : "Ctrl";
const shiftMod = isMac ? "Shift+Meta" : "Ctrl+Shift";

/** global：任何页面都生效；其余按一级入口分组，只在该入口在前台时生效（anywhere 例外）。 */
export type AppShortcutScope = "global" | PrimaryEntryId;

export interface AppShortcutSpec {
  id: string;
  scope: AppShortcutScope;
  label: string;
  /** 默认绑定，空串表示默认不绑定、留给主人自定义。 */
  binding: string;
  description?: string;
  /** 长按连续触发（如字体缩放、切换会话）；其余命令忽略长按重复。 */
  repeat?: boolean;
  /** 模块命令在其他一级入口也生效（如 News 伴随抽屉），冲突检查按全局处理。 */
  anywhere?: boolean;
}

export const appShortcuts = [
  { id: "settings", scope: "global", label: "打开设置", binding: `${mod}+Comma` },
  { id: "showShortcuts", scope: "global", label: "查看快捷键", binding: `${mod}+Slash`, description: "打开「设置 → 通用 → 快捷键」" },
  { id: "new", scope: "global", label: "新建", binding: `${mod}+KeyN`, description: "当前页面的新对话、新会话、新画布或新文档" },
  { id: "toggleSidebar", scope: "global", label: "收放左栏", binding: `${mod}+KeyB` },
  { id: "toggleRecentModule", scope: "global", label: "在 Coda 与最近模块间切换", binding: `${shiftMod}+KeyB` },
  { id: "switchEntry1", scope: "global", label: "切换到第 1 个一级入口", binding: `${mod}+Digit1`, description: "按左侧入口栏顺序，第 1 个为 Coda" },
  { id: "switchEntry2", scope: "global", label: "切换到第 2 个一级入口", binding: `${mod}+Digit2` },
  { id: "switchEntry3", scope: "global", label: "切换到第 3 个一级入口", binding: `${mod}+Digit3` },
  { id: "switchEntry4", scope: "global", label: "切换到第 4 个一级入口", binding: `${mod}+Digit4` },
  { id: "switchEntry5", scope: "global", label: "切换到第 5 个一级入口", binding: `${mod}+Digit5` },
  { id: "focusNextPane", scope: "global", label: "切换到下一个分区", binding: "F6", description: "分屏时在各分区之间移动焦点" },
  { id: "focusPrevPane", scope: "global", label: "切换到上一个分区", binding: "Shift+F6" },
  { id: "closePane", scope: "global", label: "关闭当前分区", binding: "", description: "分屏时关闭活动分区" },
  { id: "zoomIn", scope: "global", label: "放大字体", binding: `${mod}+Equal / ${shiftMod}+Equal / ${mod}+NumpadAdd`, repeat: true },
  { id: "zoomOut", scope: "global", label: "缩小字体", binding: `${mod}+Minus / ${mod}+NumpadSubtract`, repeat: true },
  { id: "zoomReset", scope: "global", label: "复位字体大小", binding: `${mod}+Digit0 / ${mod}+Numpad0` },
  { id: "bot.find", scope: "bot", label: "查找当前对话", binding: `${mod}+KeyF`, description: "按正文、附件名和内核定位已加载的消息" },
  { id: "harness.search", scope: "harness", label: "搜索", binding: `${mod}+KeyK`, description: "会话、文件、工程与命令" },
  { id: "harness.nextSession", scope: "harness", label: "下一个会话", binding: `${shiftMod}+BracketRight / Ctrl+Tab`, repeat: true },
  { id: "harness.prevSession", scope: "harness", label: "上一个会话", binding: `${shiftMod}+BracketLeft / Ctrl+Shift+Tab`, repeat: true },
  { id: "harness.toggleDiff", scope: "harness", label: "变更（Diff）面板", binding: `${shiftMod}+KeyD` },
  { id: "harness.toggleTerminal", scope: "harness", label: "远程终端面板", binding: "Ctrl+Backquote" },
  { id: "harness.toggleRight", scope: "harness", label: "收放右栏", binding: `${mod}+Backslash` },
  { id: "harness.toggleMaximize", scope: "harness", label: "放大右栏 / 还原三栏", binding: `${shiftMod}+KeyM` },
  { id: "harness.tabFiles", scope: "harness", label: "文件面板", binding: "" },
  { id: "harness.tabMemory", scope: "harness", label: "记忆面板", binding: "" },
  { id: "harness.tabRemoteFiles", scope: "harness", label: "远程文件面板", binding: "" },
  { id: "harness.toggleSwap", scope: "harness", label: "交换中栏与右栏", binding: "" },
  { id: "harness.resumeChat", scope: "harness", label: "查找历史会话", binding: "" },
  { id: "harness.refreshSessions", scope: "harness", label: "刷新会话列表", binding: "" },
  { id: "harness.pickDirectory", scope: "harness", label: "打开工程目录", binding: "" },
  { id: "science.toggleMaximize", scope: "science", label: "放大右栏 / 还原三栏", binding: `${shiftMod}+KeyM` },
  { id: "news.toggleMaximize", scope: "news", label: "切换阅读与列表视图", binding: `${shiftMod}+KeyM` },
  { id: "news.toggleDrawer", scope: "news", label: "Coda News 伴随抽屉", binding: `${shiftMod}+KeyN`, description: "在其他页面打开或收起", anywhere: true },
] as const satisfies readonly AppShortcutSpec[];

export type AppShortcutId = typeof appShortcuts[number]["id"];
export type AppShortcuts = Record<AppShortcutId, string>;

export const defaultAppShortcuts = Object.fromEntries(appShortcuts.map(item => [item.id, item.binding])) as AppShortcuts;

/** 系统与编辑保留的按键：不能绑定给应用命令（macOS 由原生菜单占用，其他平台是输入框与终端的通用编辑键）。 */
export const reservedAppShortcuts: readonly { binding: string; label: string }[] = isMac
  ? [
    { binding: "Meta+KeyQ", label: "退出" },
    { binding: "Meta+KeyW", label: "关闭窗口" },
    { binding: "Meta+KeyH", label: "隐藏" },
    { binding: "Alt+Meta+KeyH", label: "隐藏其他" },
    { binding: "Meta+KeyM", label: "最小化" },
    { binding: "Ctrl+Meta+KeyF", label: "切换全屏" },
    { binding: "Meta+KeyR", label: "重新载入" },
    { binding: "Meta+KeyZ", label: "撤销" },
    { binding: "Shift+Meta+KeyZ", label: "重做" },
    { binding: "Meta+KeyX", label: "剪切" },
    { binding: "Meta+KeyC", label: "复制" },
    { binding: "Meta+KeyV", label: "粘贴" },
    { binding: "Meta+KeyA", label: "全选" },
  ]
  : [
    { binding: "Alt+F4", label: "关闭窗口" },
    { binding: "Ctrl+KeyZ", label: "撤销" },
    { binding: "Ctrl+KeyY", label: "重做" },
    { binding: "Ctrl+Shift+KeyZ", label: "重做" },
    { binding: "Ctrl+KeyX", label: "剪切" },
    { binding: "Ctrl+KeyC", label: "复制" },
    { binding: "Ctrl+KeyV", label: "粘贴" },
    { binding: "Ctrl+KeyA", label: "全选" },
    { binding: "Ctrl+Shift+KeyC", label: "终端复制" },
    { binding: "Ctrl+Shift+KeyV", label: "终端粘贴" },
    { binding: "Ctrl+Shift+KeyF", label: "终端查找" },
  ];

const modifierNames = ["Ctrl", "Alt", "Shift", "Meta"];
const editingKeys = new Set(["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "Backspace", "Delete", "Enter", "NumpadEnter"]);

/** 校验一条命令的绑定：返回规范化后的绑定（空串为不绑定），或不可用的原因。 */
export function validateAppShortcut(value: string): { binding: string } | { error: string } {
  const binding = normalizeShortcut(value);
  if (binding === undefined) return { error: "请输入有效按键，例如 Ctrl+KeyK 或 Ctrl+Shift+BracketRight。" };
  for (const item of getShortcutBindings(binding)) {
    const parts = item.split("+");
    const key = parts.at(-1)!;
    if (item === "None" || modifierNames.includes(key)) return { error: "需要一个普通按键，不能只按修饰键。" };
    // 不带 Ctrl / ⌘ 的组合会在打字时误触（Shift、macOS 的 Option 与其他系统的 AltGr 都用来打字符）；F1–F24 例外。
    if (!parts.some(part => part === "Ctrl" || part === "Meta") && !/^F\d+$/.test(key)) {
      return { error: `需要搭配 ${isMac ? "⌘ 或 Ctrl" : `Ctrl 或 ${metaKeyLabel}`}，以免打字时误触（F1–F24 除外）。` };
    }
    const reserved = reservedAppShortcuts.find(entry => entry.binding === item);
    if (reserved) return { error: `已被系统「${reserved.label}」占用。` };
    // 方向、行首行尾、删除与回车搭配修饰键是输入框的跳词、整行删除与发送，绑给应用命令会让全应用输入框失去这些操作。
    if (editingKeys.has(key)) return { error: "方向键、Home / End、退格、删除与回车留给输入框编辑，不能绑定。" };
  }
  return { binding };
}

/** 两条命令能否同时生效：通用或跨入口命令与任何命令都会冲突，模块命令只和同一入口的冲突。 */
export function appShortcutsOverlap(a: Pick<AppShortcutSpec, "scope" | "anywhere">, b: Pick<AppShortcutSpec, "scope" | "anywhere">) {
  return a.scope === "global" || b.scope === "global" || a.anywhere === true || b.anywhere === true || a.scope === b.scope;
}

/** 已保存的覆盖值合并默认值：无效或保留的覆盖值退回默认；主人改过的键优先，与之重复的默认键让位，同类之间目录中靠前的优先，保证同一按键只对应一条命令。 */
export function resolveAppShortcuts(saved: unknown): AppShortcuts {
  const overrides = saved && typeof saved === "object" && !Array.isArray(saved) ? saved as Record<string, unknown> : {};
  const specs = appShortcuts as readonly AppShortcutSpec[];
  const custom = new Map<string, string>();
  for (const spec of specs) {
    const raw = overrides[spec.id];
    const result = typeof raw === "string" ? validateAppShortcut(raw) : undefined;
    if (result && "binding" in result) custom.set(spec.id, result.binding);
  }
  const resolved = {} as Record<string, string>;
  const taken: { spec: AppShortcutSpec; bindings: string[] }[] = [];
  for (const spec of [...specs.filter(item => custom.has(item.id)), ...specs.filter(item => !custom.has(item.id))]) {
    const bindings = getShortcutBindings(custom.get(spec.id) ?? spec.binding)
      .filter(binding => !taken.some(other => appShortcutsOverlap(spec, other.spec) && other.bindings.includes(binding)));
    resolved[spec.id] = bindings.join(" / ");
    taken.push({ spec, bindings });
  }
  return resolved as AppShortcuts;
}

// 所印字符到按键代号：字母与常用标点按当前键盘布局所印字符认键（Dvorak 的 Ctrl+X 仍是剪切、AZERTY 的 Ctrl+, 仍是设置），
// 其余（俄文等非拉丁布局、Shift 后的符号、Alt 组合出的特殊字符、Tab 等功能键与小键盘）按物理键位。
// 「+」并到 Equal 键：德语等布局有单独的 + 键，Ctrl++ 与美式 Ctrl+= 一样放大字体。
const punctuationCodes: Record<string, string> = {
  ",": "Comma", ".": "Period", "/": "Slash", ";": "Semicolon", "'": "Quote", "[": "BracketLeft", "]": "BracketRight",
  "\\": "Backslash", "`": "Backquote", "-": "Minus", "=": "Equal", "+": "Equal",
};

type AppShortcutKeyEvent = Pick<CanvasShortcutKeyEvent, "key" | "code" | "ctrlKey" | "altKey" | "shiftKey" | "metaKey">;

/**
 * 一次按键可能对应的按键串，按优先顺序：数字行与反引号键先按物理键位（AZERTY、捷克、意大利等布局在这一排印的是符号，
 * ⌘1… 与 Ctrl+` 照样按位置认），再按所印字符（AZERTY 印着「-」的 6 键仍可缩小字体）；其余只按所印字符认。
 * 录制取第一个，匹配依次尝试，保证录下来的键与按下时认出的键一致。
 */
export function appShortcutCandidates(event: AppShortcutKeyEvent): string[] {
  const physical = shortcutFromEvent(event);
  const key = event.code.startsWith("Numpad") || event.key.length !== 1 ? "" : event.key.toLowerCase();
  const code = /^[a-z]$/.test(key) ? `Key${key.toUpperCase()}` : /^\d$/.test(key) ? `Digit${key}` : punctuationCodes[key];
  // DOM KeyboardEvent 的修饰键是原型访问器，展开事件对象会丢掉它们。
  const printed = code && code !== event.code ? shortcutFromEvent({
    code, key: event.key, ctrlKey: event.ctrlKey, altKey: event.altKey, shiftKey: event.shiftKey, metaKey: event.metaKey,
  }) : physical;
  if (!/^(?:Digit\d|Backquote)$/.test(event.code)) return [printed];
  return printed === physical ? [physical] : [physical, printed];
}

/** 应用快捷键的按键串（录制用）：见 appShortcutCandidates。 */
export function appShortcutFromEvent(event: AppShortcutKeyEvent) {
  return appShortcutCandidates(event)[0]!;
}

const macModifierSymbols: Record<string, string> = { Ctrl: "⌃", Alt: "⌥", Shift: "⇧", Meta: "⌘" };

/** 提示文字用的紧凑写法：只取第一组按键，macOS 写作 ⇧⌘B，其他平台写作 Ctrl+Shift+B；未绑定返回空串。 */
export function appShortcutHint(binding: string) {
  const first = getShortcutBindings(binding)[0];
  if (!first) return "";
  const parts = first.split("+");
  const key = shortcutLabel(parts.pop()!);
  if (isMac) return [...modifierNames.filter(name => parts.includes(name)).map(name => macModifierSymbols[name]), key].join("");
  return [...parts.map(name => name === "Meta" ? metaKeyLabel : name), key].join("+");
}
