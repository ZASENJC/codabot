import { ref } from "vue";
import { IconBolt, IconShieldCheck, IconSparkles } from "@tabler/icons-vue";
import type { HarnessLinkCommandMode, HarnessLinkStatus } from "@coda/contracts/harnessRemote";

// 本机命令的授权模式（设计 harnessRemoteLinkDesign §16）：状态签与面板的文案、完全访问剩余时间的时钟，
// 以及开启弹窗按绑定记住的默认模式（只记逐条确认与智能允许，完全访问每次重新选）。

export const commandModeLabels: Record<HarnessLinkCommandMode, string> = {
  ask: "逐条确认",
  smart: "智能允许",
  full: "完全访问",
};

export const commandModeIcons = { ask: IconShieldCheck, smart: IconSparkles, full: IconBolt } satisfies Record<HarnessLinkCommandMode, unknown>;

// 剩余时间按分钟显示，半分钟刷新一次就够；只在有人读的时候才开时钟。
const now = ref(Date.now());
let clock: ReturnType<typeof setInterval> | undefined;
function ensureClock() {
  if (!clock) clock = setInterval(() => { now.value = Date.now(); }, 30_000);
}

/** 完全访问剩余分钟数（有时限时），向上取整、至少 1。 */
export function fullAccessLeft(link: HarnessLinkStatus | undefined): number | undefined {
  if (!link?.fullAccessUntil || link.settings.commandMode !== "full") return undefined;
  ensureClock();
  return Math.max(1, Math.ceil((link.fullAccessUntil - now.value) / 60_000));
}

/** 状态签与面板上的模式文案，如「智能允许」「完全访问 · 剩 52 分钟」。 */
export function commandModeText(link: HarnessLinkStatus | undefined): string {
  const mode = link?.settings.commandMode ?? "ask";
  const left = fullAccessLeft(link);
  return left === undefined ? commandModeLabels[mode] : `${commandModeLabels[mode]} · 剩 ${left} 分钟`;
}

const storageKey = (bindingId: string) => `codaHarnessLinkMode:${bindingId}`;

/** 开启弹窗的默认模式：上次在这个绑定上选的逐条确认或智能允许。 */
export function rememberedMode(bindingId: string): HarnessLinkCommandMode {
  try {
    return localStorage.getItem(storageKey(bindingId)) === "smart" ? "smart" : "ask";
  } catch {
    return "ask";
  }
}

export function rememberMode(bindingId: string, mode: HarnessLinkCommandMode) {
  if (mode === "full") return;
  try {
    localStorage.setItem(storageKey(bindingId), mode);
  } catch {
    // 存不下就算了，下次照常默认逐条确认
  }
}
