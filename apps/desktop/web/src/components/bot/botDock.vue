<template>
  <nav class="botDock" aria-label="Coda、群聊与分组">
    <div ref="scroller" class="dockScroll" :class="{ dropOut: dropKey === 'out' }" @wheel="scrollSideways" @pointermove="pan">
      <transition-group tag="ul" name="card" class="dockTrack" @beforeLeave="pinLeaving">
        <li v-for="entry in entries" :key="entry.key" class="dockItem" :class="{ isFolder: Boolean(entry.folder), folderGroup: Boolean(entry.folder) && entry.folder?.id === openFolder }" data-rise>
          <template v-if="entry.folder">
            <botCard
              kind="folder"
              :folder="entry.folder"
              :members="entry.bots"
              :open="entry.folder.id === openFolder"
              :dropTarget="dropKey === `folder:${entry.folder.id}`"
              :dropBefore="dropKey === `before:folder:${entry.folder.id}`"
              :dropAfter="dropKey === `after:folder:${entry.folder.id}`"
              :dragging="draggingFolderId === entry.folder.id"
              :data-folder-card="entry.folder.id"
              @pointerdown="pressFolder($event, entry.folder.id)"
              @click="!wasDragging() && (openFolder = openFolder === entry.folder.id ? undefined : entry.folder.id)"
              @contextmenu.prevent="menuAt($event, { kind: 'folder', folder: entry.folder })" />
            <transition-group tag="ul" name="spread" class="folderMembers" @beforeLeave="pinLeaving">
              <li v-for="(bot, index) in entry.folder.id === openFolder ? entry.bots : []" :key="bot.file" :style="{ '--index': index }">
                <botCard
                  kind="bot"
                  :bot="bot"
                  :active="bot.file === active"
                  :selected="selectedCards.includes(bot.file)"
                  :dropTarget="dropKey === `bot:${bot.file}`"
                  :dropBefore="dropKey === `before:member:${bot.file}`"
                  :dropAfter="dropKey === `after:member:${bot.file}`"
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
            :dropBefore="dropKey === `before:${entry.bot.file}`"
            :dropAfter="dropKey === `after:${entry.bot.file}`"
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
import { createEasedFollow } from "@/lib/easedFollow";
import botCard from "./botCard.vue";
import { useCardDrag } from "./cardDrag";
import { bots, byCreation, dockOrder, errorMessage, folderOf, folders, selectedCards, toggleCardSelection, type BotFolder, type BotSummary } from "./botState";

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
// 默认按创建先后排（分组排在最早成员的位置），拖动排列后按保存的 dockOrder 顺序渲染，分组内按 folder.items 顺序渲染。
const entries = computed(() => {
  const ordered = [...bots.value].sort(byCreation);
  const byFile = new Map(ordered.map(bot => [bot.file, bot]));
  const placed = new Set<string>();
  const defaults: Entry[] = [];
  for (const bot of ordered) {
    if (placed.has(bot.file)) continue;
    const folder = folders.value.find(item => item.items.includes(bot.file));
    if (!folder) {
      defaults.push({ key: bot.file, bot, bots: [] });
      continue;
    }
    const members = folder.items.flatMap(file => {
      const matched = byFile.get(file);
      return matched ? [matched] : [];
    });
    members.forEach(item => placed.add(item.file));
    defaults.push({ key: `folder:${folder.id}`, folder, bots: members });
  }
  if (!dockOrder.value.length) return defaults;
  const map = new Map(defaults.map(entry => [entry.key, entry]));
  const result: Entry[] = [];
  for (const key of dockOrder.value) {
    const entry = map.get(key);
    if (!entry) continue;
    map.delete(key);
    result.push(entry);
  }
  for (const entry of map.values()) result.push(entry);
  return result;
});

const { press, pressFolder, draggingFiles, draggingFolderId, dropKey, wasDragging } = useCardDrag({
  scroller,
  getOrderKeys: () => entries.value.map(entry => entry.key),
  onDrop: async (drag, target) => {
    selectedCards.value = [];
    try {
      const folder = await target.apply(drag);
      if (folder) openFolder.value = folder;
    } catch (error) {
      ElMessage.error(errorMessage(error, "调整卡片失败，请重试"));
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
  panFollow.stop();
  element.scrollLeft += event.deltaY;
}

// 鼠标在卡牌栏上左右滑动即平移整排牌：指针在左右留白处对应首尾两端，中间按比例换算，每张牌都够得到，也不会滑出两端。
// 拖动卡牌时由 cardDrag 在两端滚动；触屏照常手指横滑。
const panFollow = createEasedFollow({
  read: () => scroller.value?.scrollLeft ?? 0,
  apply: value => { if (scroller.value) scroller.value.scrollLeft = value; },
  settle: 0.5,
});

function pan(event: PointerEvent) {
  const element = scroller.value;
  if (!element || event.pointerType !== "mouse" || draggingFiles.value.length || draggingFolderId.value) return;
  const overflow = element.scrollWidth - element.clientWidth;
  if (overflow <= 0) return;
  const rect = element.getBoundingClientRect();
  const style = getComputedStyle(element);
  const start = rect.left + parseFloat(style.paddingLeft);
  const span = Math.max(1, rect.width - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight));
  panFollow.to(Math.round(Math.min(1, Math.max(0, (event.clientX - start) / span)) * overflow));
}
onBeforeUnmount(panFollow.stop);

// 离场的牌先固定在原位再脱离排版，其余的牌平滑补位。
function pinLeaving(element: Element) {
  const item = element as HTMLElement;
  Object.assign(item.style, { left: `${item.offsetLeft}px`, top: `${item.offsetTop}px`, width: `${item.offsetWidth}px`, height: `${item.offsetHeight}px` });
}
</script>

<style scoped lang="scss">
.botDock {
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
    // 收起：底色先快速退掉；分组的内边距常驻，展开与收起时容器尺寸不跳变。
    transition: background-color var(--uiDurationFast) var(--uiEaseExit);

    // 分组牌与成员的间距放在首个成员上：收起后成员脱离排版，不会留下空列表的间隔。
    .folderMembers > li:first-child:not(.spread-leave-active) { margin-left: var(--uiSpace12); }

    &.isFolder {
      margin: calc(var(--uiSpace8) * -1) 0;
      padding: var(--uiSpace8);
    }

    &.folderGroup {
      background: color-mix(in srgb, var(--uiBrandTint) 80%, transparent);
      transition: background-color var(--uiDurationFold) var(--uiEaseOutExpo);
    }
  }

  @media (max-width: 760px) {
    --sidePad: 68px;

    .dockScroll { padding: var(--uiSpace24) var(--uiSpace12) var(--uiSpace20) var(--sidePad); }
    .dockTrack, .folderMembers { gap: var(--uiSpace8); }
    .dockItem .folderMembers > li:first-child:not(.spread-leave-active) { margin-left: var(--uiSpace8); }
  }
}

// 键盘打开时卡牌仍保留挂载与会话状态，把竖向空间让给当前对话。
:global(html.keyboardOpen) .botDock { display: none; }

// 牌进出：从下方浮起，离场时缩小淡出，其余的牌弹性补位。
.card-enter-active, .card-leave-active, .card-move { transition: opacity 280ms var(--uiEaseStandard), transform 460ms var(--uiEaseSpring); }
.card-leave-active { position: absolute; }
.card-enter-from { opacity: 0; transform: translateY(28px) scale(0.9); }
.card-leave-to { opacity: 0; transform: scale(0.8); }

// 分组展开：成员从这叠牌后面依次滑出，减速到位不回弹；收起时对称缓入缓出地收回去。
.spread-enter-active { transition: opacity var(--uiDurationSlow) var(--uiEaseOutExpo), transform var(--uiDurationFold) var(--uiEaseOutExpo); transition-delay: calc(var(--index) * 40ms); }
.spread-leave-active { position: absolute; transition: opacity var(--uiDurationFold) var(--uiEaseInOut), transform var(--uiDurationFold) var(--uiEaseInOut); }
.spread-move { transition: transform var(--uiDurationFold) var(--uiEaseInOut); }
.spread-enter-from, .spread-leave-to { opacity: 0; transform: translateX(-56px) scale(0.86) rotate(-6deg); }

@media (prefers-reduced-motion: reduce) {
  .card-enter-active, .card-leave-active, .card-move, .spread-enter-active, .spread-leave-active, .spread-move { transition: none; }
}
</style>
