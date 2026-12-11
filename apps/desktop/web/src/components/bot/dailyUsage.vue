<template>
  <transition name="usagePill">
    <div v-if="pillVisible" class="usagePill" role="group" aria-label="昨日用量">
      <button ref="openButton" type="button" class="pillOpen" @click="print">
        <icon-receipt :size="18" aria-hidden="true" />
        昨日用量
      </button>
      <button type="button" class="pillClose" aria-label="关闭昨日用量，今天不再显示" title="今天不再显示" @click="dismiss">
        <icon-x :size="16" aria-hidden="true" />
      </button>
    </div>
  </transition>
  <transition name="printer" @afterEnter="printer?.focus({ preventScroll: true })" @afterLeave="printerLeft">
    <section
      v-if="printing && view"
      ref="printer"
      class="usagePrinter"
      :class="{ detached: !paperAttached }"
      role="dialog"
      :aria-label="`${view.title}打印口`"
      tabindex="-1"
      @keydown.esc.stop="closePrinter">
      <div class="receiptFeed" :class="{ fed }">
        <div
          v-if="paperAttached"
          ref="paperHandle"
          class="paperHandle"
          :class="{ fed, dragging: Boolean(drag) }"
          :style="handleStyle"
          :title="fed ? '点击或向上拖动撕下小票' : undefined"
          @animationend="paperFed"
          @pointerdown="pressPaper"
          @pointermove="dragPaper"
          @pointerup="releasePaper"
          @pointercancel="springBack">
          <usageReceipt class="receiptPaper" :view="view" @close="closePrinter" />
        </div>
      </div>
      <div class="printerBody" aria-hidden="true">
        <span class="printerSlot" />
        <span class="printerBrand">CODA</span>
        <span class="printerLight" />
      </div>
    </section>
  </transition>
  <transition name="receiptStage" @afterLeave="focusPill">
    <div
      v-if="centered && view"
      ref="stage"
      class="receiptStage"
      role="dialog"
      aria-modal="true"
      :aria-label="view.title"
      tabindex="-1"
      @keydown.esc.stop="closeReceipt"
      @keydown.tab="keepFocus">
      <div class="stageScrim" @click="closeReceipt" />
      <div class="stageColumn">
        <div ref="card" class="receiptCard">
          <usageReceipt class="torn" :view="view" @close="closeReceipt" />
        </div>
        <transition name="shareRise">
          <div v-if="shareVisible" class="shareActions">
            <actionButton
              variant="ink"
              size="medium"
              compactTouch
              class="shareButton"
              :loading="sharing"
              title="把小票保存为图片"
              @click="share">
              <icon-share v-if="!sharing" :size="16" aria-hidden="true" />
              <span>分享</span>
            </actionButton>
            <p class="shareHint">在任意 Coda 对话里发送「{{ printTodayCommand }}」，随时打印今天的用量</p>
          </div>
        </transition>
      </div>
    </div>
  </transition>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { IconReceipt, IconShare, IconX } from "@tabler/icons-vue";
import type { DailyUsage } from "@coda/contracts/desktop";
import { paneContext } from "@/lib/paneContext";
import actionButton from "@/components/ui/actionButton.vue";
import { toast } from "@/components/ui/toast";
import saveFile from "@/lib/saveFile";
import { reducedMotion } from "@/lib/reducedMotion";
import { botRequest, errorMessage } from "./botState";
import { buildReceiptView, isPrintTodayCommand, printTodayCommand } from "./receiptView";
import { playFeedSound, playTearSound, prepareReceiptSound } from "./receiptSound";
import usageReceipt from "./usageReceipt.vue";

// 每天零点或当天首次打开 Coda 时，右上角出现「昨日用量」胶囊；点开后卡牌栏沉下去换成打印口，伴着走纸声吐出一张白色小票。
// 出完纸可以点一下或往上拽把它撕下来，1 秒没动就自动撕下；撕下的小票飞到屏幕正中，完全落定后底下出现「分享」，保存带背景的小票图片。
// 关闭胶囊只对当天生效（记在本设备），次日零点再出现；昨天没有用量时不出现。printing 由 Coda 页用来收起卡牌栏。
// 在任意 Coda 对话里发送「打印我今天的用量小票」（runCommand，经对话作用域的本地口令接入）同样走这套效果，打印今天到目前为止的用量。
// 手机 Coda 也挂这个组件（打印期间由 printing 收起卡牌带）：covered 表示设置等覆盖页盖在上面，此时收起胶囊，正在打印或展示的小票也一并收起；
// 胶囊位置与打印口的让位由外层用 --usagePillTop、--usagePrinterAvoid 调整。
const printing = defineModel<boolean>("printing", { default: false });
const { covered = false } = defineProps<{ covered?: boolean }>();

const dismissedKey = "coda.dailyUsageDismissed";
const autoTearDelay = 1000;
const tapSlop = 6;
const tearDistance = 64;
const dismissed = ref((() => { try { return localStorage.getItem(dismissedKey) ?? undefined; } catch { return undefined; } })());
const today = ref(dateKey(new Date()));
const yesterday = ref(dateKey(new Date(Date.now() - 86400000)));
const usage = shallowRef<DailyUsage>();
const printedAt = ref(new Date());
// 正在打印或展示的那一张：胶囊打昨天的，口令打今天的；内容在打印时定格，之后再查到的数据不改它。
const receipt = shallowRef<{ usage: DailyUsage; title: string }>();
const view = computed(() => receipt.value && buildReceiptView(receipt.value.usage, printedAt.value, receipt.value.title));
const paperAttached = ref(false);
const fed = ref(false);
const centered = ref(false);
const shareVisible = ref(false);
const sharing = ref(false);
const openButton = ref<HTMLButtonElement>();
const printer = ref<HTMLElement>();
const paperHandle = ref<HTMLElement>();
const stage = ref<HTMLElement>();
const card = ref<HTMLElement>();
// 只认「昨天」那份数据：跨日后新的一天查询失败时，不把前天的小票当昨日用量展示。
const pillVisible = computed(() => !covered && !printing.value && !centered.value && dismissed.value !== today.value
  && usage.value?.date === yesterday.value && Boolean(usage.value.totals.tokens));

// 口令读取今天用量时按序号核对：等待期间点了胶囊打印或离开 Coda，这次读取作废，回来的数据不再弹出打印口。
let todaySeq = 0;
let pendingToday = 0;

function dateKey(date: Date) {
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

// 动效时长与曲线读全局 token（规范 §9.4），减弱动效时时长为 0。
const rootToken = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();
const durationToken = (name: string) => Number.parseFloat(rootToken(name)) || 0;

let midnightTimer: ReturnType<typeof setTimeout> | undefined;
async function refresh() {
  clearTimeout(midnightTimer);
  const now = new Date();
  // 过零点 1 秒再查；休眠中定时器可能不准，唤醒后由可见性变化补查。
  midnightTimer = setTimeout(() => void refresh(), new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1).getTime() - now.getTime() + 1000);
  today.value = dateKey(now);
  const date = dateKey(new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1));
  yesterday.value = date;
  // 正在看的小票不中途换内容，收起后再查。
  if (printing.value || centered.value || dismissed.value === today.value || usage.value?.date === date) return;
  try {
    usage.value = await botRequest<DailyUsage>("get", "/api/usage/daily", { date });
  } catch {
    // 用量只是提示：读取失败时不显示胶囊，切回 Coda、页面重新可见或零点时再试。
  }
}

// Coda 页在屏上（分屏时非活动分区也算）就刷新与打印用量。
const codaPane = paneContext("bot");
watch(() => codaPane.isVisible(), active => {
  if (active) void refresh();
  else pendingToday = 0;
}, { immediate: true });
const onVisible = () => { if (document.visibilityState === "visible" && codaPane.isVisible()) void refresh(); };
document.addEventListener("visibilitychange", onVisible);

function dismiss() {
  dismissed.value = today.value;
  try { localStorage.setItem(dismissedKey, today.value); } catch { /* 只在本次打开期间生效 */ }
}

function print() {
  pendingToday = 0;
  if (usage.value) startPrint(usage.value, "昨日用量小票");
}

// 口令在发送手势里同步调用：先启动音频，再去读今天的用量；正在打印、展示或读取时不重复打印。
function runCommand(prompt: string) {
  if (!isPrintTodayCommand(prompt)) return false;
  if (printing.value || centered.value || pendingToday) {
    toast.info("小票已经在打印了");
    return true;
  }
  prepareReceiptSound();
  const request = ++todaySeq;
  pendingToday = request;
  botRequest<DailyUsage>("get", "/api/usage/daily", { date: dateKey(new Date()) })
    .then(data => { if (pendingToday === request && codaPane.isVisible()) startPrint(data, "今日用量小票"); })
    .catch(error => { if (pendingToday === request) toast.error(errorMessage(error, "读取今天的用量失败，请重试")); })
    .finally(() => { if (pendingToday === request) pendingToday = 0; });
  return true;
}

// 小票在打印口或居中时收起它并返回 true；等待中的今日读取一并作废。手机返回键先调这里，进入覆盖页时也调。
function closeOverlay() {
  pendingToday = 0;
  if (centered.value) {
    closeReceipt();
    return true;
  }
  if (!printing.value) return false;
  closePrinter();
  return true;
}
watch(() => covered, value => { if (value) closeOverlay(); });

defineExpose({ runCommand, closeOverlay });

function startPrint(data: DailyUsage, title: string) {
  prepareReceiptSound();
  receipt.value = { usage: data, title };
  printedAt.value = new Date();
  fed.value = false;
  paperAttached.value = true;
  printing.value = true;
  // 与出纸动画同步：卡牌栏沉下（Slow）、打印口弹起（SpringGentle）后开始走纸，走纸用两个 SpringGentle 时长。
  playFeedSound(durationToken("--uiDurationSlow") + durationToken("--uiDurationSpringGentle"), durationToken("--uiDurationSpringGentle") * 2);
}

let autoTearTimer: ReturnType<typeof setTimeout> | undefined;
function armAutoTear() {
  clearTimeout(autoTearTimer);
  autoTearTimer = setTimeout(() => void tear(), autoTearDelay);
}

function paperFed(event: AnimationEvent) {
  if (!event.animationName.startsWith("receiptFeed")) return;
  fed.value = true;
  armAutoTear();
}

// 出完纸后可以捏住往上拽：纵向跟手（往下只有一点阻尼），横向跟一半并带点倾斜；拽过 64px 就撕下，轻点一下也撕下。
type Drag = { id: number; x: number; y: number; dx: number; dy: number };
const drag = shallowRef<Drag>();
const tilt = (value: Drag) => Math.max(-8, Math.min(8, value.dx * 0.06));
const handleStyle = computed(() => drag.value ? { transform: `translate(${drag.value.dx}px, ${drag.value.dy}px) rotate(${tilt(drag.value)}deg)` } : undefined);

function pressPaper(event: PointerEvent) {
  if (!fed.value || !event.isPrimary || (event.target as Element).closest("button")) return;
  clearTimeout(autoTearTimer);
  paperHandle.value?.setPointerCapture(event.pointerId);
  drag.value = { id: event.pointerId, x: event.clientX, y: event.clientY, dx: 0, dy: 0 };
}

function dragPaper(event: PointerEvent) {
  const current = drag.value;
  if (!current || event.pointerId !== current.id) return;
  const moved = event.clientY - current.y;
  const next = { ...current, dx: (event.clientX - current.x) * 0.5, dy: Math.min(moved, 0) + Math.max(moved, 0) * 0.15 };
  drag.value = next;
  if (-next.dy > tearDistance || Math.abs(next.dx) > tearDistance) void tear();
}

function releasePaper(event: PointerEvent) {
  const current = drag.value;
  if (!current || event.pointerId !== current.id) return;
  if (Math.hypot(current.dx, current.dy) < tapSlop) void tear();
  else springBack();
}

// 没拽够就松手：弹回原位，重新等 1 秒。
function springBack() {
  if (!drag.value) return;
  const element = paperHandle.value;
  const from = handleStyle.value?.transform;
  drag.value = undefined;
  if (element && from && !reducedMotion()) {
    element.animate([{ transform: from }, { transform: "none" }], { duration: durationToken("--uiDurationSpringPlayful"), easing: rootToken("--uiSpringPlayful") });
  }
  armAutoTear();
}

// 撕下：记下纸在打印口的位置，换到正中的舞台上再从原位飞过去（FLIP）；打印口随后沉下、卡牌栏弹回。
async function tear() {
  const handle = paperHandle.value;
  if (!handle || !paperAttached.value) return;
  clearTimeout(autoTearTimer);
  playTearSound();
  const from = handle.getBoundingClientRect();
  const angle = drag.value ? tilt(drag.value) : 0;
  drag.value = undefined;
  paperAttached.value = false;
  shareVisible.value = false;
  centered.value = true;
  await nextTick();
  printing.value = false;
  flyToCenter(from, angle);
}

function flyToCenter(from: DOMRect, angle: number) {
  stage.value?.focus({ preventScroll: true });
  const element = card.value;
  const landed = () => { shareVisible.value = true; };
  if (!element || reducedMotion()) return landed();
  const to = element.getBoundingClientRect();
  element.animate(
    [{ transform: `translate(${from.left - to.left}px, ${from.top - to.top}px) rotate(${angle}deg)` }, { transform: "none" }],
    { duration: durationToken("--uiDurationSpringPlayful"), easing: rootToken("--uiSpringPlayful") },
  ).finished.then(landed, landed);
}

// 还在打印口时关掉：小票被扯走，打印口沉下。
function closePrinter() {
  clearTimeout(autoTearTimer);
  if (paperAttached.value) playTearSound();
  drag.value = undefined;
  printing.value = false;
  void refresh();
}

// 收起后马上又点开时，旧打印口离场结束才回调，此时新一轮已经在出纸，不能清掉它的状态。
function printerLeft() {
  if (printing.value) return;
  paperAttached.value = false;
  fed.value = false;
  if (!centered.value) focusPill();
}

function closeReceipt() {
  centered.value = false;
  shareVisible.value = false;
  void refresh();
}

function focusPill() {
  openButton.value?.focus({ preventScroll: true });
}

// 居中小票盖着整页：Tab 在小票里的关闭键、内容区与分享键之间循环，不落到遮罩后的卡牌与菜单上。
function keepFocus(event: KeyboardEvent) {
  const root = stage.value;
  const items = root ? [...root.querySelectorAll<HTMLElement>("button:not([disabled]), [tabindex='0']")] : [];
  if (!root || !items.length) return;
  const first = items[0]!;
  const last = items.at(-1)!;
  const active = document.activeElement;
  if (event.shiftKey && (active === first || active === root)) {
    event.preventDefault();
    last.focus();
  } else if (!event.shiftKey && (active === last || !root.contains(active))) {
    event.preventDefault();
    first.focus();
  }
}

async function share() {
  const paper = card.value?.querySelector(".usageReceipt");
  if (!view.value || !paper || sharing.value) return;
  sharing.value = true;
  try {
    const { renderReceiptImage } = await import("./receiptImage");
    const image = await renderReceiptImage(view.value, paper);
    if (await saveFile(image, `codaUsage${view.value.date.replaceAll("-", "")}.png`)) toast.success("小票图片已保存");
  } catch (error) {
    toast.error(errorMessage(error, "保存小票图片失败，请重试"));
  } finally {
    sharing.value = false;
  }
}

onBeforeUnmount(() => {
  document.removeEventListener("visibilitychange", onVisible);
  clearTimeout(midnightTimer);
  clearTimeout(autoTearTimer);
});
</script>

<style scoped lang="scss">
// 与报错通知同一位置：页面右上角距视口 16，macOS 窗口在拖动带下方；手机放在页头下方。
.usagePill {
  position: fixed;
  top: var(--usagePillTop, calc(var(--windowInsetTop) + var(--uiSpace16)));
  right: max(var(--uiSpace16), env(safe-area-inset-right));
  z-index: var(--uiZNotification);
  display: flex;
  align-items: center;
  gap: var(--uiSpace2);
  height: 40px;
  padding: var(--uiSpace4);
  border-radius: var(--uiRadiusFull);
  background: var(--uiMaterialGlass);
  box-shadow: var(--uiShadowFloat);
  -webkit-backdrop-filter: blur(20px) saturate(180%);
  backdrop-filter: blur(20px) saturate(180%);

  button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    height: 32px;
    padding: 0;
    border: none;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover { background: var(--uiFillDefault); }
    &:active { background: var(--uiFillStrong); }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); }
  }

  .pillOpen {
    gap: var(--uiSpace6);
    padding: 0 var(--uiSpace12) 0 var(--uiSpace8);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    font-weight: 500;
  }

  .pillClose {
    width: 32px;
    color: var(--uiTextSecondary);
  }
}

// 出现用弹簧（transform）+ OutExpo（opacity），离开只淡出。
.usagePill-enter-active { transition: transform var(--uiDurationSpringPlayful) var(--uiSpringPlayful), opacity var(--uiDurationBase) var(--uiEaseOutExpo); }
.usagePill-leave-active { transition: opacity var(--uiDurationFast) var(--uiEaseExit); }
.usagePill-enter-from { opacity: 0; transform: translateY(-12px) scale(0.92); }
.usagePill-leave-to { opacity: 0; }

// 打印口占据卡牌栏的位置：卡牌栏沉下（Slow）后打印口弹起，再一段段吐出小票；撕下后打印口直接沉下，还没撕就关掉时小票先被扯走。
.usagePrinter {
  --bodyHeight: 52px;
  --slitTop: 16px;
  --slitHeight: 6px;
  --enterDelay: var(--uiDurationSlow);
  --feedDelay: calc(var(--uiDurationSlow) + var(--uiDurationSpringGentle));
  position: fixed;
  right: 0;
  bottom: calc(max(var(--uiSpace16), env(safe-area-inset-bottom)) + var(--uiSpace8));
  left: 0;
  z-index: var(--uiZPopover);
  width: min(360px, calc(100% - var(--uiSpace32)));
  height: var(--bodyHeight);
  margin: 0 auto;
  outline: none;

  // 出纸窗：下沿对齐出纸缝中线，纸从缝里往上走；上方留出锯齿与阴影的位置。出完纸后不再裁切，纸可以被拽出窗外。
  .receiptFeed {
    position: absolute;
    right: var(--uiSpace12);
    bottom: calc(var(--bodyHeight) - var(--slitTop) - var(--slitHeight) / 2);
    left: var(--uiSpace12);
    z-index: 2;
    display: flex;
    justify-content: center;
    padding: var(--uiSpace24) var(--uiSpace12) 0;
    overflow: hidden;

    &.fed { overflow: visible; }
  }

  .paperHandle {
    width: min(320px, 100%);

    &.fed {
      cursor: grab;
      touch-action: none;
      user-select: none;
    }

    &.dragging { cursor: grabbing; }
  }

  // 每一段都用 OutExpo 减速，连起来是打印机一顿一顿走纸的节奏。
  .receiptPaper { animation: receiptFeed calc(var(--uiDurationSpringGentle) * 2) var(--uiEaseOutExpo) var(--feedDelay) both; }

  .printerBody {
    position: relative;
    z-index: 1;
    height: 100%;
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgElevated);
    box-shadow: var(--uiShadowFloat);

    .printerSlot {
      position: absolute;
      top: var(--slitTop);
      right: var(--uiSpace8);
      left: var(--uiSpace8);
      height: var(--slitHeight);
      border-radius: var(--uiRadiusFull);
      background: var(--uiBgCanvas);
    }

    .printerBrand {
      position: absolute;
      bottom: var(--uiSpace6);
      left: var(--uiSpace16);
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      font-weight: 600;
      letter-spacing: 0.3em;
    }

    // 走纸时闪烁的工作灯，出完纸常亮。
    .printerLight {
      position: absolute;
      right: var(--uiSpace16);
      bottom: calc(var(--uiSpace6) + 5px);
      width: 6px;
      height: 6px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrand);
      animation: printerBlink var(--uiDurationSlow) var(--uiEaseStandard) var(--feedDelay) 4 alternate;
    }
  }

  &.printer-enter-active {
    transition: transform var(--uiDurationSpringGentle) var(--uiSpringGentle) var(--enterDelay), opacity var(--uiDurationBase) var(--uiEaseOutExpo) var(--enterDelay);
  }

  &.printer-leave-active {
    transition: transform var(--uiDurationSlow) var(--uiEaseExit) var(--uiDurationSlow), opacity var(--uiDurationSlow) var(--uiEaseExit) var(--uiDurationSlow);

    .receiptFeed { overflow: visible; }
    .receiptPaper { animation: receiptTear var(--uiDurationSlow) var(--uiEaseExit) both; }
  }

  // 小票已撕下飞走，打印口不用等，直接沉下。
  &.detached.printer-leave-active { transition-delay: 0s; }

  &.printer-enter-from, &.printer-leave-to { opacity: 0; transform: translateY(calc(100% + var(--uiSpace24))); }

  // 窄窗口让开左下角的悬浮用户按钮（44px + 间距 8）；手机没有悬浮按钮，让位为 0。
  @media (max-width: 760px) {
    :where(:root:not(.moduleSplit)) & {
      right: max(var(--uiSpace16), env(safe-area-inset-right));
      left: calc(max(var(--uiSpace16), env(safe-area-inset-left)) + var(--usagePrinterAvoid, calc(44px + var(--uiSpace8))));
      width: auto;
      margin: 0;

      .receiptFeed { right: var(--uiSpace8); left: var(--uiSpace8); padding-inline: var(--uiSpace4); }
    }
  }

  // 分屏时按分区宽度判断（打印口相对分区定位）。
  @container codaPane (max-width: 760px) {
    right: max(var(--uiSpace16), env(safe-area-inset-right));
    left: calc(max(var(--uiSpace16), env(safe-area-inset-left)) + var(--usagePrinterAvoid, calc(44px + var(--uiSpace8))));
    width: auto;
    margin: 0;

    .receiptFeed { right: var(--uiSpace8); left: var(--uiSpace8); padding-inline: var(--uiSpace4); }
  }
}

// 撕下后的小票居中摆在遮罩上，底下是分享按钮；点遮罩、按 Esc 或小票右上角关闭。
.receiptStage {
  position: fixed;
  inset: 0;
  z-index: var(--uiZPopover);
  display: grid;
  place-items: center;
  padding: calc(max(var(--windowInsetTop), env(safe-area-inset-top, 0px)) + var(--uiSpace16)) var(--uiSpace16) max(var(--uiSpace16), env(safe-area-inset-bottom));
  outline: none;

  .stageScrim {
    position: absolute;
    inset: 0;
    background: var(--uiScrim);
    transition: opacity var(--uiDurationSlow) var(--uiEaseOutExpo);
  }

  .stageColumn {
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--uiSpace24);
    width: min(320px, 100%);
  }

  // 小票下面还要放分享按钮与说明，可视高度多让出一些。
  .receiptCard {
    --receiptReserve: 230px;
    width: 100%;
  }

  .shareActions {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--uiSpace8);
  }

  .shareButton.actionButton {
    height: 40px;
    padding: 0 var(--uiSpace20);
    border-radius: var(--uiRadiusFull);
    box-shadow: var(--uiShadowFloat);
    font-size: var(--uiFontBody);
  }

  // 说明小字放在玻璃底的胶囊里，遮罩在深浅色下明暗不同，直接压在遮罩上会看不清。
  .shareHint {
    margin: 0;
    padding: var(--uiSpace4) var(--uiSpace12);
    border-radius: var(--uiRadiusFull);
    background: var(--uiMaterialGlass);
    box-shadow: none;
    -webkit-backdrop-filter: blur(20px) saturate(180%);
    backdrop-filter: blur(20px) saturate(180%);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    text-align: center;
  }
}

.receiptStage-enter-from .stageScrim { opacity: 0; }
.receiptStage-leave-active {
  transition: opacity var(--uiDurationSlow) var(--uiEaseExit);

  .receiptCard { transition: transform var(--uiDurationSlow) var(--uiEaseExit); }
}
.receiptStage-leave-to {
  opacity: 0;

  .receiptCard { transform: translateY(var(--uiSpace12)) scale(0.96); }
}

// 小票落定后分享按钮与说明从下方弹入。
.shareRise-enter-active { transition: transform var(--uiDurationSpringGentle) var(--uiSpringGentle), opacity var(--uiDurationBase) var(--uiEaseOutExpo); }
.shareRise-enter-from { opacity: 0; transform: translateY(var(--uiSpace12)) scale(0.9); }

@keyframes receiptFeed {
  0% { transform: translateY(100%); }
  30% { transform: translateY(68%); }
  55% { transform: translateY(40%); }
  80% { transform: translateY(14%); }
  100% { transform: none; }
}

@keyframes receiptTear {
  to { opacity: 0; transform: translateY(calc(var(--uiSpace24) * -1)) rotate(-2deg); }
}

@keyframes printerBlink {
  to { opacity: 0.25; }
}
</style>
