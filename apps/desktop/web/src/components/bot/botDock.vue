<template>
  <nav class="botDock" aria-label="Coda、群聊与分组">
    <div ref="scroller" class="dockScroll" :class="{ dropOut: dropKey === 'out' }" @wheel="scrollSideways" @pointermove="pan">
      <transition-group tag="ul" name="card" class="dockTrack" @beforeLeave="pinLeaving">
        <li v-for="entry in entries" :key="entry.key" class="dockItem" :class="{ isFolder: Boolean(entry.folder), folderGroup: entry.folder ? isOpen(entry.folder.id) : false }" :data-folder-group="entry.folder?.id" :style="entry.folder ? { '--folderStops': folderWashStops(entry.bots.map(item => item.file)) || undefined } : undefined" data-rise>
          <template v-if="entry.folder">
            <botCard
              kind="folder"
              :folder="entry.folder"
              :members="entry.bots"
              :open="isOpen(entry.folder.id)"
              :dropTarget="dropKey === `folder:${entry.folder.id}`"
              :dropBefore="dropKey === `before:folder:${entry.folder.id}`"
              :dropAfter="dropKey === `after:folder:${entry.folder.id}`"
              :dragging="draggingFolderId === entry.folder.id"
              :data-folder-card="entry.folder.id"
              @pointerdown="pressFolder($event, entry.folder.id)"
              @click="!wasDragging() && toggleFolder(entry.folder.id)"
              @contextmenu.prevent="menuAt($event, { kind: 'folder', folder: entry.folder })" />
            <transition-group tag="ul" name="spread" class="folderMembers" @afterEnter="revealActive">
              <li v-for="(bot, index) in isOpen(entry.folder.id) ? entry.bots : []" :key="bot.file" :style="{ '--index': index }">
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
import { bots, byCreation, dockOrder, errorMessage, folderOf, folderWashStops, folders, selectedCards, toggleCardSelection, type BotFolder, type BotSummary } from "./botState";

export type DockMenuTarget = { kind: "bot"; file: string } | { kind: "bots"; files: string[] } | { kind: "folder"; folder: BotFolder };

// 底部卡牌栏：bot、群聊与分组按创建先后排成一手牌，分组是一叠，点开后成员在它旁边展开。
// active 为正在对话的 bot；再点它打开操作菜单。鼠标把一张牌拖到另一张上即合成分组，拖到分组外即移出。
// 按住 Shift 点牌逐张多选，选中的牌一起拖动或用右键菜单一起整理；不按 Shift 点牌、点到牌以外或按 Esc 取消。
const { active, creating = false, menuOpen = false } = defineProps<{ active?: string; creating?: boolean; menuOpen?: boolean }>();
const emit = defineEmits<{
  select: [file: string];
  create: [];
  menu: [anchor: DOMRect, target: DockMenuTarget];
}>();
const scroller = ref<HTMLElement>();
// 可以同时展开多个分组，只在本次打开期间记住。
const openFolders = ref<string[]>([]);
const isOpen = (id: string) => openFolders.value.includes(id);
function expandFolder(id: string) {
  if (!isOpen(id)) openFolders.value = [...openFolders.value, id];
}
function toggleFolder(id: string) {
  openFolders.value = isOpen(id) ? openFolders.value.filter(item => item !== id) : [...openFolders.value, id];
}
// 分组被解散后去掉失效的 id。
watch(folders, list => {
  const ids = new Set(list.map(folder => folder.id));
  if (openFolders.value.some(id => !ids.has(id))) openFolders.value = openFolders.value.filter(id => ids.has(id));
});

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
      if (folder) expandFolder(folder);
    } catch (error) {
      ElMessage.error(errorMessage(error, "调整卡片失败，请重试"));
    }
  },
});

// 正在对话的 bot 在分组里时展开那个分组，并把它滚到可见处；只在它所在分组变化时展开，手动收起后不再反复打开。
watch(() => active && folderOf(active)?.id, id => { if (id) expandFolder(id); }, { immediate: true });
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

// 右键、安卓长按或键盘触发：菜单固定在卡牌顶部弹出，不跟随指针位置。
function menuAt(event: MouseEvent, target: DockMenuTarget) {
  emit("menu", (event.currentTarget as HTMLElement).getBoundingClientRect(), target);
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
// 拖动卡牌时由 cardDrag 在两端滚动；触屏照常手指横滑。操作菜单打开期间停住，菜单始终贴在卡牌顶部。
const panFollow = createEasedFollow({
  read: () => scroller.value?.scrollLeft ?? 0,
  apply: value => { if (scroller.value) scroller.value.scrollLeft = value; },
  settle: 0.5,
});
watch(() => menuOpen, open => { if (open) panFollow.stop(); });

function pan(event: PointerEvent) {
  const element = scroller.value;
  if (!element || menuOpen || event.pointerType !== "mouse" || draggingFiles.value.length || draggingFolderId.value) return;
  const overflow = element.scrollWidth - element.clientWidth;
  if (overflow <= 0) return;
  const rect = element.getBoundingClientRect();
  const style = getComputedStyle(element);
  const start = rect.left + parseFloat(style.paddingLeft);
  const span = Math.max(1, rect.width - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight));
  panFollow.to(Math.round(Math.min(1, Math.max(0, (event.clientX - start) / span)) * overflow));
}
onBeforeUnmount(panFollow.stop);

// 外层离场的牌先固定在原位再脱离排版，其余的牌平滑补位。
function pinLeaving(element: Element) {
  const item = element as HTMLElement;
  Object.assign(item.style, { left: `${item.offsetLeft}px`, top: `${item.offsetTop}px`, width: `${item.offsetWidth}px`, height: `${item.offsetHeight}px` });
}

// 分组展开时成员从 0 宽逐渐撑开，nextTick 时滚动位置还不准；展开结束后再把正在对话的牌滚到可见处。
function revealActive(element: Element) {
  if (active && element.querySelector(`[data-file="${CSS.escape(active)}"]`)) element.scrollIntoView({ behavior: "smooth", block: "nearest", inline: "nearest" });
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

    // 分组的内边距常驻；展开后整组铺成员头像色的淡渐变（与分组牌同一组色标），收起时与成员收拢同步淡出。
    // 渐变无法过渡，底色放在伪元素上只过渡透明度；它排在牌与成员列表之前，自然垫在下面。
    &.isFolder {
      position: relative;
      margin: calc(var(--uiSpace8) * -1) 0;
      padding: var(--uiSpace8);

      &::before {
        content: "";
        position: absolute;
        inset: 0;
        border-radius: inherit;
        background: linear-gradient(90deg, var(--folderStops, var(--uiBrandTint), var(--uiBrandTint)));
        opacity: 0;
        transition: opacity var(--uiDurationFold) var(--uiEaseInOut);
        pointer-events: none;
      }
    }

    &.folderGroup::before {
      opacity: 1;
      transition-timing-function: var(--uiEaseOutExpo);
    }
  }

  @media (max-width: 760px) {
    --sidePad: 68px;

    .dockScroll { padding: var(--uiSpace24) var(--uiSpace12) var(--uiSpace20) var(--sidePad); }
    .dockTrack { gap: var(--uiSpace8); }
  }
}

// 键盘打开时卡牌仍保留挂载与会话状态，把竖向空间让给当前对话。
:global(html.keyboardOpen) .botDock { display: none; }

// 牌进出：从下方浮起，离场时缩小淡出，其余的牌弹性补位。写在 .botDock .dockItem 下才能盖过 .dockItem 的底色过渡，
// 否则 Vue 判定 card-move 没有 transform 过渡而跳过补位。
.botDock .dockItem {
  &.card-enter-active, &.card-leave-active, &.card-move { transition: opacity 280ms var(--uiEaseStandard), transform 460ms var(--uiEaseSpring), background-color var(--uiDurationFold) var(--uiEaseInOut); }
  &.card-leave-active { position: absolute; }
  &.card-enter-from { opacity: 0; transform: translateY(28px) scale(0.9); }
  &.card-leave-to { opacity: 0; transform: scale(0.8); }
}

// 分组成员始终留在排版里：展开与收起时列宽和左间距在 0 与整张牌之间过渡，分组容器随之伸缩，右侧的牌顺着排版平滑补位。
// 列模板必须是 minmax(0, …)，否则牌的固定宽度会撑住 0fr。
.botDock .folderMembers {
  gap: 0;

  > li {
    --memberGap: var(--uiSpace12);
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    margin-left: var(--memberGap);

    &.spread-enter-active {
      transition: opacity var(--uiDurationSlow) var(--uiEaseOutExpo), transform var(--uiDurationFold) var(--uiEaseOutExpo), grid-template-columns var(--uiDurationFold) var(--uiEaseOutExpo), margin-left var(--uiDurationFold) var(--uiEaseOutExpo);
      transition-delay: calc(var(--index) * 40ms);
    }
    // 收拢时成员牌仍以整张宽度溢出绘制，先较快淡出，避免半透明的牌压在补位过来的牌上。
    &.spread-leave-active {
      pointer-events: none;
      transition: opacity var(--uiDurationBase) var(--uiEaseExit), transform var(--uiDurationFold) var(--uiEaseInOut), grid-template-columns var(--uiDurationFold) var(--uiEaseInOut), margin-left var(--uiDurationFold) var(--uiEaseInOut);
    }
    &.spread-move { transition: transform var(--uiDurationFold) var(--uiEaseInOut); }
    &.spread-enter-from, &.spread-leave-to { opacity: 0; transform: translateX(-56px) scale(0.86) rotate(-6deg); grid-template-columns: minmax(0, 0fr); margin-left: 0; }
  }
}

@media (max-width: 760px) {
  .botDock .folderMembers > li { --memberGap: var(--uiSpace8); }
}

@media (prefers-reduced-motion: reduce) {
  .botDock .dockItem { &.card-enter-active, &.card-leave-active, &.card-move { transition: none; } }
  .botDock .folderMembers > li { &.spread-enter-active, &.spread-leave-active, &.spread-move { transition: none; } }
}
</style>
