<template>
  <nav class="botDock" aria-label="Coda、群聊与分组">
    <div ref="scroller" class="dockScroll" :class="{ dropOut: dropKey === 'out' }" @wheel="scrollSideways" @pointermove="pan">
      <transition-group tag="ul" name="card" class="dockTrack" @beforeLeave="pinLeaving">
        <li v-for="entry in entries" :key="entry.key" class="dockItem" :class="{ folderGroup: Boolean(entry.folder) && entry.folder?.id === openFolder }" data-rise>
          <template v-if="entry.folder">
            <botCard
              kind="folder"
              :folder="entry.folder"
              :members="entry.bots"
              :open="entry.folder.id === openFolder"
              :dropTarget="dropKey === `folder:${entry.folder.id}`"
              :data-folder-card="entry.folder.id"
              @click="openFolder = openFolder === entry.folder.id ? undefined : entry.folder.id"
              @contextmenu.prevent="menuAt($event, { kind: 'folder', folder: entry.folder })" />
            <transition-group tag="ul" name="spread" class="folderMembers" @beforeLeave="pinLeaving">
              <li v-for="(bot, index) in entry.folder.id === openFolder ? entry.bots : []" :key="bot.file" :style="{ '--index': index }">
                <botCard
                  kind="bot"
                  :bot="bot"
                  :active="bot.file === active"
                  :selected="selectedCards.includes(bot.file)"
                  :dropTarget="dropKey === `bot:${bot.file}`"
                  :dragging="draggingFiles.includes(bot.file)"
                  :data-file="bot.file"
                  :data-folder="entry.folder.id"
                  @pointerdown="press($event, bot.file, entry.folder.id)"
                  @click="clickBot($event, bot.file)"
                  @contextmenu.prevent="botMenuAt($event, bot.file)" />
              </li>
            </transition-group>
          </template>
          <botCard
            v-else-if="entry.bot"
            kind="bot"
            :bot="entry.bot"
            :active="entry.bot.file === active"
            :selected="selectedCards.includes(entry.bot.file)"
            :dropTarget="dropKey === `bot:${entry.bot.file}`"
            :dragging="draggingFiles.includes(entry.bot.file)"
            :data-file="entry.bot.file"
            @pointerdown="press($event, entry.bot.file)"
            @click="clickBot($event, entry.bot.file)"
            @contextmenu.prevent="botMenuAt($event, entry.bot.file)" />
        </li>
        <li v-if="bots.length" key="add" class="dockItem" data-rise>
          <botCard kind="add" :active="creating" @click="emit('create')" />
        </li>
      </transition-group>
    </div>
  </nav>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { ElMessage } from "element-plus";
import botCard from "./botCard.vue";
import { useCardDrag } from "./cardDrag";
import { bots, byCreation, errorMessage, folderOf, folders, selectedCards, toggleCardSelection, type BotFolder, type BotSummary } from "./botState";

export type DockMenuTarget = { kind: "bot"; file: string } | { kind: "bots"; files: string[] } | { kind: "folder"; folder: BotFolder };

// 底部卡牌栏：bot、群聊与分组按创建先后排成一手牌，分组是一叠，点开后成员在它旁边展开。
// active 为正在对话的 bot；再点它打开操作菜单。鼠标把一张牌拖到另一张上即合成分组，拖到分组外即移出。
// 按住 Shift 点牌逐张多选，选中的牌一起拖动或用右键菜单一起整理；不按 Shift 点牌、点到牌以外或按 Esc 取消。
const { active, creating = false } = defineProps<{ active?: string; creating?: boolean }>();
const emit = defineEmits<{
  select: [file: string];
  create: [];
  menu: [anchor: DOMRect, target: DockMenuTarget];
}>();
const scroller = ref<HTMLElement>();
const openFolder = ref<string>();

type Entry = { key: string; bot?: BotSummary; folder?: BotFolder; bots: BotSummary[] };
// 分组排在它最早的成员所在的位置。
const entries = computed(() => {
  const ordered = [...bots.value].sort(byCreation);
  const placed = new Set<string>();
  const result: Entry[] = [];
  for (const bot of ordered) {
    if (placed.has(bot.file)) continue;
    const folder = folders.value.find(item => item.items.includes(bot.file));
    if (!folder) {
      result.push({ key: bot.file, bot, bots: [] });
      continue;
    }
    const members = ordered.filter(item => folder.items.includes(item.file));
    members.forEach(item => placed.add(item.file));
    result.push({ key: `folder:${folder.id}`, folder, bots: members });
  }
  return result;
});

const { press, draggingFiles, dropKey, wasDragging } = useCardDrag({
  scroller,
  onDrop: async (drag, target) => {
    selectedCards.value = [];
    try {
      const folder = await target.apply(drag);
      if (folder) openFolder.value = folder;
    } catch (error) {
      ElMessage.error(errorMessage(error, "整理分组失败，请重试"));
    }
  },
});

// 正在对话的 bot 在分组里时展开那个分组，并把它滚到可见处；只在它所在分组变化时展开，手动收起后不再反复打开。
watch(() => active && folderOf(active)?.id, id => { if (id) openFolder.value = id; }, { immediate: true });
watch(() => active, async file => {
  await nextTick();
  scroller.value?.querySelector(`[data-file="${file}"]`)?.scrollIntoView({ behavior: "smooth", block: "nearest", inline: "nearest" });
});

function clickBot(event: MouseEvent, file: string) {
  if (wasDragging()) return;
  if (event.shiftKey) return toggleCardSelection(file);
  const hadSelection = selectedCards.value.length > 0;
  selectedCards.value = [];
  if (file === active && !hadSelection) emit("menu", (event.currentTarget as HTMLElement).getBoundingClientRect(), { kind: "bot", file });
  else emit("select", file);
}

function clearOutside(event: PointerEvent) {
  if (selectedCards.value.length && event.target instanceof Element && !event.target.closest(".botCard")) selectedCards.value = [];
}
function clearOnEscape(event: KeyboardEvent) {
  if (event.key === "Escape" && !event.defaultPrevented) selectedCards.value = [];
}
window.addEventListener("pointerdown", clearOutside);
window.addEventListener("keydown", clearOnEscape);
onBeforeUnmount(() => {
  window.removeEventListener("pointerdown", clearOutside);
  window.removeEventListener("keydown", clearOnEscape);
});

// 右键或安卓长按：在指针处打开；键盘触发（坐标为 0）时对齐卡牌。
function menuAt(event: MouseEvent, target: DockMenuTarget) {
  const card = event.currentTarget as HTMLElement;
  emit("menu", event.clientX || event.clientY ? new DOMRect(event.clientX, event.clientY, 0, 0) : card.getBoundingClientRect(), target);
}

// 在多选中的牌上打开时操作全部选中的牌；在其他牌上打开时只操作这一张。
function botMenuAt(event: MouseEvent, file: string) {
  const selected = selectedCards.value;
  if (selected.length > 1 && selected.includes(file)) return menuAt(event, { kind: "bots", files: selected });
  selectedCards.value = [];
  menuAt(event, { kind: "bot", file });
}

// 竖向滚轮在卡牌栏上横向滚动。
function scrollSideways(event: WheelEvent) {
  const element = scroller.value;
  if (!element || event.ctrlKey || Math.abs(event.deltaX) >= Math.abs(event.deltaY) || element.scrollWidth <= element.clientWidth) return;
  event.preventDefault();
  stopPan();
  element.scrollLeft += event.deltaY;
}

// 鼠标在卡牌栏上左右滑动即平移整排牌：指针在左右留白处对应首尾两端，中间按比例换算，每张牌都够得到，也不会滑出两端。
// 拖动卡牌时由 cardDrag 在两端滚动；触屏照常手指横滑。
const panEase = 0.2;
const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");
let panTarget = 0;
let panPosition = 0;
let panFrame = 0;

function pan(event: PointerEvent) {
  const element = scroller.value;
  if (!element || event.pointerType !== "mouse" || draggingFiles.value.length) return;
  const overflow = element.scrollWidth - element.clientWidth;
  if (overflow <= 0) return;
  const rect = element.getBoundingClientRect();
  const style = getComputedStyle(element);
  const start = rect.left + parseFloat(style.paddingLeft);
  const span = Math.max(1, rect.width - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight));
  panTarget = Math.round(Math.min(1, Math.max(0, (event.clientX - start) / span)) * overflow);
  if (reducedMotion.matches) {
    element.scrollLeft = panTarget;
    return;
  }
  if (panFrame) return;
  panPosition = element.scrollLeft;
  panFrame = requestAnimationFrame(panStep);
}

// 自己记录小数位置，避免浏览器把 scrollLeft 取整后停不下来。
function panStep() {
  const element = scroller.value;
  panPosition += (panTarget - panPosition) * panEase;
  if (Math.abs(panTarget - panPosition) < 0.5) panPosition = panTarget;
  if (element) element.scrollLeft = panPosition;
  panFrame = element && panPosition !== panTarget ? requestAnimationFrame(panStep) : 0;
}

function stopPan() {
  cancelAnimationFrame(panFrame);
  panFrame = 0;
}
onBeforeUnmount(stopPan);

// 离场的牌先固定在原位再脱离排版，其余的牌平滑补位。
function pinLeaving(element: Element) {
  const item = element as HTMLElement;
  Object.assign(item.style, { left: `${item.offsetLeft}px`, top: `${item.offsetTop}px`, width: `${item.offsetWidth}px`, height: `${item.offsetHeight}px` });
}
</script>

<style scoped lang="scss">
.botDock {
  --spring: cubic-bezier(0.34, 1.36, 0.64, 1);
  --sidePad: 84px;
  position: relative;
  display: flex;
  align-items: flex-end;
  flex-shrink: 0;
  padding-bottom: env(safe-area-inset-bottom);

  .dockScroll {
    flex: 1;
    min-width: 0;
    overflow: auto hidden;
    padding: var(--uiSpace32) var(--sidePad) var(--uiSpace24);
    border-radius: var(--uiRadiusLg);
    overscroll-behavior-x: contain;
    scrollbar-width: none;
    mask-image: linear-gradient(to right, transparent, #000 var(--sidePad), #000 calc(100% - var(--uiSpace32)), transparent);
    transition: background-color var(--uiDurationBase) var(--uiEaseStandard);

    &::-webkit-scrollbar { display: none; }
    &.dropOut { background: var(--uiFillSubtle); }
  }

  .dockTrack, .folderMembers {
    position: relative;
    display: flex;
    align-items: flex-end;
    gap: var(--uiSpace12);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .dockTrack {
    width: max-content;
    margin: 0 auto;
  }

  .dockItem {
    display: flex;
    align-items: flex-end;
    border-radius: var(--uiRadiusLg);
    transition: background-color var(--uiDurationSlow) var(--uiEaseStandard);

    &.folderGroup {
      gap: var(--uiSpace12);
      margin: calc(var(--uiSpace8) * -1) 0;
      padding: var(--uiSpace8);
      background: var(--uiFillSubtle);
    }
  }

  @media (max-width: 760px) {
    --sidePad: 68px;

    .dockScroll { padding: var(--uiSpace24) var(--uiSpace12) var(--uiSpace20) var(--sidePad); }
    .dockTrack, .folderMembers, .dockItem.folderGroup { gap: var(--uiSpace8); }
  }
}

// 牌进出：从下方浮起，离场时缩小淡出，其余的牌弹性补位。
.card-enter-active, .card-leave-active, .card-move { transition: opacity 280ms var(--uiEaseStandard), transform 460ms var(--spring); }
.card-leave-active { position: absolute; }
.card-enter-from { opacity: 0; transform: translateY(28px) scale(0.9); }
.card-leave-to { opacity: 0; transform: scale(0.8); }

// 分组展开：成员从这叠牌后面依次滑出；收起时收回去。
.spread-enter-active, .spread-leave-active, .spread-move { transition: opacity 260ms var(--uiEaseStandard), transform 480ms var(--spring); }
.spread-enter-active { transition-delay: calc(var(--index) * 40ms); }
.spread-leave-active { position: absolute; }
.spread-enter-from, .spread-leave-to { opacity: 0; transform: translateX(-56px) scale(0.86) rotate(-6deg); }

@media (prefers-reduced-motion: reduce) {
  .card-enter-active, .card-leave-active, .card-move, .spread-enter-active, .spread-leave-active, .spread-move { transition: none; }
}
</style>
