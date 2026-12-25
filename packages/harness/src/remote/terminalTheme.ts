import type { ITheme } from "@xterm/xterm";

// 浅色模式的 ANSI 16 色（终端内容色，不另设 token）：xterm 默认色板按深色底设计，黄、青、白与各亮色在浅色底板上几乎看不清。
// 灰阶参照设计规范的文字色（black 为主文字、white 为次级、brightBlack 为三级），红、绿、黄、蓝以语义文字色与品牌文字色为基准；
// 每一色在浅色终端底板 `#F0F1F4` 上对比度都不低于 4.5:1。
const lightAnsi: ITheme = {
  black: "#14171D",
  red: "#C4242B",
  green: "#0A6D37",
  yellow: "#7D5000",
  blue: "#1F63B0",
  magenta: "#8A3FB8",
  cyan: "#0F6E7A",
  white: "#4B5059",
  brightBlack: "#686D77",
  brightRed: "#B3241F",
  brightGreen: "#18794E",
  brightYellow: "#8F5B00",
  brightBlue: "#246EB7",
  brightMagenta: "#9E44C4",
  brightCyan: "#0F7581",
  brightWhite: "#5C616B",
};

// 浅色模式要求文字与所在格底色至少 4.5:1（WCAG AA）：远端程序按深色主题直接输出的真彩色（如 Claude Code 默认的深色主题、
// 白色与浅灰文字）由 xterm 逐格压暗到可读；暗淡（SGR 2）文字按一半比例要求。深色模式保持 xterm 原样。
const lightContrastRatio = 4.5;

/** 查找命中的底色（xterm 只收 `#RRGGBB`）；当前命中由选区色显示。 */
export function searchColors(element: HTMLElement) {
  const match = getComputedStyle(element).colorScheme === "light" ? "#BBD8F2" : "#22384B";
  return { matchBackground: match, matchOverviewRuler: match, activeMatchColorOverviewRuler: match };
}

/** 按当前主题读终端配色：底色、前景与选区跟随设计 token，浅色模式另换 ANSI 色板并开启最低对比度。 */
export function terminalAppearance(element: HTMLElement): { theme: ITheme; minimumContrastRatio: number } {
  const style = getComputedStyle(element);
  const read = (name: string, fallback: string) => style.getPropertyValue(name).trim() || fallback;
  const theme: ITheme = {
    background: read("--uiTerminalBg", "#0d0e11"),
    foreground: read("--uiTextPrimary", "#e7e9ee"),
    cursor: read("--uiTextPrimary", "#e7e9ee"),
    // xterm 把不透明的选区色按 30% 叠在底板上：取品牌主色，浅深两色下选区都清楚可见（淡蓝容器色叠出来几乎看不见）。
    selectionBackground: read("--uiBrand", "#86c5fa"),
  };
  // 深色下品牌色偏亮，选中的文字改用底板色才看得清；浅色由下面的最低对比度兜底。
  if (style.colorScheme !== "light") return { theme: { ...theme, selectionForeground: theme.background }, minimumContrastRatio: 1 };
  return { theme: { ...theme, ...lightAnsi }, minimumContrastRatio: lightContrastRatio };
}
