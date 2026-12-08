<template>
  <nav class="cardRail" aria-label="Coda、群聊与分组">
    <div ref="scroller" class="railScroll" @scroll.passive="onScroll" @scrollend="settle">
      <ul class="railTrack">
        <li
          v-for="entry in entries"
          :key="entry.key"
          class="railItem"
          :class="{ isMember: Boolean(entry.memberOf), isFirstMember: entry.firstMember, isLastMember: entry.lastMember, isCentered: centered === entry.key }"
          :style="entry.memberOf ? { '--folderStops': folderWashStops(memberFiles(entry.memberOf)) || undefined } : undefined"
          :data-key="entry.key">
          <botCard
            v-if="entry.kind === 'folder'"
            kind="folder"
            :folder="entry.folder"
            :members="entry.members"
            :open="openFolder === entry.folder.id"
            @pointerdown="press($event, entry)"
            @contextmenu.prevent
            @click="tap(entry)" />
          <botCard
            v-else-if="entry.kind === 'bot'"
            kind="bot"
            :bot="entry.bot"
            :active="entry.bot.file === active"
            @pointerdown="press($event, entry)"
            @contextmenu.prevent
            @click="tap(entry)" />
          <botCard v-else kind="add" @click="tap(entry)" />
        </li>
      </ul>
    </div>
  </nav>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { haptic } from "@/lib/haptics";
import { prefersReducedMotion } from "@/components/ui/glowBreath";
import botCard from "@/components/bot/botCard.vue";
import { bots, effectiveDockKeys, folderOf, folderWashStops, folders, type BotFolder, type BotSummary } from "@/components/bot/botState";

// 手机卡牌带（docs/mobileCodaDesign.md M-D3）：与桌面卡牌栏同一套牌与顺序，横向滚动吸附，停在中央的 bot 牌即当前会话。
// 点牌把它滚到中央；分组牌点开后成员在它后面就地展开；长按牌打开操作菜单；末尾是新建牌。
export type RailTarget = { kind: "bot"; file: string } | { kind: "folder"; folder: BotFolder };
type Entry =
  | { kind: "bot"; key: string; bot: BotSummary; memberOf?: string; firstMember?: boolean; lastMember?: boolean }
  | { kind: "folder"; key: string; folder: BotFolder; members: BotSummary[]; memberOf?: undefined; firstMember?: undefined; lastMember?: undefined }
  | { kind: "add"; key: "add"; memberOf?: undefined; firstMember?: undefined; lastMember?: undefined };

const { active } = defineProps<{ active?: string }>();
const emit = defineEmits<{ select: [file: string]; create: []; action: [target: RailTarget] }>();
const scroller = ref<HTMLElement>();
const openFolder = ref<string>();
// 当前停在中央（或正经过中央）的牌；滚动经过时只触感，停稳后才切换会话。
const centered = ref<string>();
let programmatic = false;
let settleTimer: ReturnType<typeof setTimeout> | undefined;
let longPress: { pointerId: number; x: number; y: number; timer: number; fired: boolean } | undefined;
let suppressClick = false;

const entries = computed<Entry[]>(() => {
  const list: Entry[] = [];
  for (const key of effectiveDockKeys()) {
    if (key.startsWith("folder:")) {
      const folder = folders.value.find(item => `folder:${item.id}` === key);
      if (!folder) continue;
      const members = folder.items.flatMap(file => bots.value.filter(bot => bot.file === file));
      if (!members.length) continue;
      list.push({ kind: "folder", key, folder, members });
      if (openFolder.value === folder.id) {
        members.forEach((bot, index) => list.push({
          kind: "bot", key: `member:${bot.file}`, bot, memberOf: folder.id, firstMember: index === 0, lastMember: index === members.length - 1,
        }));
      }
      continue;
    }
    const bot = bots.value.find(item => item.file === key);
    if (bot) list.push({ kind: "bot", key: `bot:${bot.file}`, bot });
  }
  list.push({ kind: "add", key: "add" });
  return list;
});

function memberFiles(folderId: string) {
  return folders.value.find(folder => folder.id === folderId)?.items ?? [];
}

function entryKeyOf(file: string) {
  const folder = folderOf(file);
  return folder ? `member:${file}` : `bot:${file}`;
}

function itemOf(key: string) {
  return scroller.value?.querySelector<HTMLElement>(`[data-key="${CSS.escape(key)}"]`) ?? undefined;
}

// 离滚动区中线最近的牌。
function nearestKey() {
  const element = scroller.value;
  if (!element) return undefined;
  const middle = element.getBoundingClientRect().left + element.clientWidth / 2;
  let best: { key: string; distance: number } | undefined;
  for (const item of element.querySelectorAll<HTMLElement>(".railItem")) {
    const box = item.getBoundingClientRect();
    const distance = Math.abs(box.left + box.width / 2 - middle);
    if (!best || distance < best.distance) best = { key: item.dataset.key ?? "", distance };
  }
  return best?.key;
}

function scrollToKey(key: string, smooth: boolean) {
  const element = scroller.value;
  const item = itemOf(key);
  if (!element || !item) return;
  const target = item.offsetLeft + item.offsetWidth / 2 - element.clientWidth / 2;
  if (Math.abs(element.scrollLeft - target) < 1) {
    centered.value = key;
    return;
  }
  programmatic = true;
  centered.value = key;
  element.scrollTo({ left: target, behavior: smooth && !prefersReducedMotion() ? "smooth" : "auto" });
  scheduleSettle();
}

function onScroll() {
  const key = nearestKey();
  if (key && key !== centered.value) {
    centered.value = key;
    if (!programmatic) haptic("tap");
  }
  scheduleSettle();
}

// 不支持 scrollend 的内核用防抖兜底；两者都会走到 settle，重复调用无副作用。
function scheduleSettle() {
  clearTimeout(settleTimer);
  settleTimer = setTimeout(settle, 160);
}

function settle() {
  clearTimeout(settleTimer);
  settleTimer = undefined;
  const wasProgrammatic = programmatic;
  programmatic = false;
  const key = nearestKey();
  if (!key) return;
  centered.value = key;
  if (wasProgrammatic) return;
  const entry = entries.value.find(item => item.key === key);
  if (entry?.kind === "bot" && entry.bot.file !== active) emit("select", entry.bot.file);
}

function tap(entry: Entry) {
  if (suppressClick) {
    suppressClick = false;
    return;
  }
  if (entry.kind === "add") {
    emit("create");
    return;
  }
  if (entry.kind === "folder") {
    const opening = openFolder.value !== entry.folder.id;
    openFolder.value = opening ? entry.folder.id : undefined;
    void nextTick(() => {
      // 展开后把第一位成员带到中央；收起时停在分组牌上。
      const first = entry.members[0];
      scrollToKey(opening && first ? `member:${first.file}` : entry.key, true);
    });
    return;
  }
  if (entry.bot.file !== active) emit("select", entry.bot.file);
  scrollToKey(entry.key, true);
}

function press(event: PointerEvent, entry: Entry) {
  if (!event.isPrimary || event.button !== 0 || entry.kind === "add") return;
  clearLongPress();
  const target: RailTarget = entry.kind === "folder" ? { kind: "folder", folder: entry.folder } : { kind: "bot", file: entry.bot.file };
  longPress = {
    pointerId: event.pointerId, x: event.clientX, y: event.clientY, fired: false,
    timer: window.setTimeout(() => {
      if (!longPress) return;
      longPress.fired = true;
      suppressClick = true;
      window.getSelection()?.removeAllRanges();
      haptic("long");
      emit("action", target);
    }, 480),
  };
}

function clearLongPress() {
  if (longPress) window.clearTimeout(longPress.timer);
  longPress = undefined;
}

function movePress(event: PointerEvent) {
  if (longPress?.pointerId === event.pointerId && !longPress.fired && Math.hypot(event.clientX - longPress.x, event.clientY - longPress.y) > 8) clearLongPress();
}

function endPress(event: PointerEvent) {
  if (longPress?.pointerId !== event.pointerId) return;
  const fired = longPress.fired;
  clearLongPress();
  // 长按已打开菜单：松手后浏览器仍会补一次 click，下一拍再放开拦截。
  if (fired) window.setTimeout(() => { suppressClick = false; }, 400);
}

// 当前会话或所属分组变化（启动、新建、移入分组、从别处打开）时把它带到中央；所在分组自动展开。
watch(() => [active, active ? folderOf(active)?.id : undefined] as const, async ([file, folderId]) => {
  if (!file) return;
  if (folderId && openFolder.value !== folderId) openFolder.value = folderId;
  await nextTick();
  const key = entryKeyOf(file);
  if (centered.value !== key) scrollToKey(key, centered.value !== undefined);
}, { immediate: true });

// 列表刷新（改名、移动、删除）后若中央的牌不见了，回到当前会话。
watch(entries, async () => {
  await nextTick();
  if (centered.value && itemOf(centered.value)) return;
  if (active) scrollToKey(entryKeyOf(active), false);
});

onMounted(() => {
  window.addEventListener("pointermove", movePress, true);
  window.addEventListener("pointerup", endPress, true);
  window.addEventListener("pointercancel", endPress, true);
  if (active) void nextTick(() => scrollToKey(entryKeyOf(active), false));
});

onBeforeUnmount(() => {
  clearTimeout(settleTimer);
  clearLongPress();
  window.removeEventListener("pointermove", movePress, true);
  window.removeEventListener("pointerup", endPress, true);
  window.removeEventListener("pointercancel", endPress, true);
});
</script>

<style scoped lang="scss">
.cardRail {
  --railCardW: 62px;
  position: relative;
  flex-shrink: 0;
  overflow: hidden;
  -webkit-user-select: none;
  user-select: none;
  -webkit-touch-callout: none;
  // 两侧渐隐：卡牌从边缘淡入，中央的牌最清晰。
  mask-image: linear-gradient(90deg, transparent, #000 18%, #000 82%, transparent);
  -webkit-mask-image: linear-gradient(90deg, transparent, #000 18%, #000 82%, transparent);
}

.railScroll {
  overflow-x: auto;
  overflow-y: hidden;
  overscroll-behavior-x: contain;
  scroll-snap-type: x mandatory;
  scrollbar-width: none;
  -webkit-overflow-scrolling: touch;

  &::-webkit-scrollbar { display: none; }
}

.railTrack {
  display: flex;
  align-items: flex-end;
  gap: var(--uiSpace12);
  width: max-content;
  margin: 0;
  // 首尾留出半屏，任意一张牌都能停到中央；顶部留出当前牌抬起的高度，底部留出指示条。
  padding: 18px calc(50vw - var(--railCardW) / 2) var(--uiSpace16);
  list-style: none;
}

.railItem {
  position: relative;
  flex-shrink: 0;
  scroll-snap-align: center;
  transition: opacity var(--uiDurationBase) var(--uiEaseStandard);

  // 展开的分组成员：底下铺一条组内头像色的淡渐变，首尾圆角，与分组牌连成一组。
  &.isMember::before {
    position: absolute;
    inset: -6px calc(var(--uiSpace12) / -2);
    border-radius: 0;
    background: linear-gradient(135deg, var(--folderStops, var(--uiBrandTint), var(--uiBrandTint)));
    opacity: 0.55;
    content: "";
  }

  &.isFirstMember::before { border-start-start-radius: var(--uiRadiusMd); border-end-start-radius: var(--uiRadiusMd); }
  &.isLastMember::before { border-start-end-radius: var(--uiRadiusMd); border-end-end-radius: var(--uiRadiusMd); }
}

@media (prefers-reduced-motion: reduce) {
  .railItem { transition: none; }
}
</style>
