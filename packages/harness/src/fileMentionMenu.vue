<template>
  <!-- 输入框始终保有焦点：浮层只接管上下键、回车与 Esc，点选也不移走焦点 -->
  <div v-if="query !== undefined" class="fileMentionMenu" @mousedown.prevent>
    <div v-if="matches.paths.length" :id="listId" ref="listRef" class="fileMentionList" role="listbox" aria-label="工程文件">
      <button
        v-for="(item, position) in items"
        :id="`${listId}-${position}`"
        :key="item.path"
        type="button"
        role="option"
        tabindex="-1"
        class="fileMentionItem"
        :class="{ active: position === activeIndex }"
        :aria-selected="position === activeIndex"
        :title="item.path"
        @pointermove="($event.movementX || $event.movementY) && (activePath = item.path)"
        @click="select(item.path)">
        <component :is="item.icon" :size="15" class="itemIcon" aria-hidden="true" />
        <span class="itemName">{{ item.name }}</span>
        <span v-if="item.dir" class="itemDir" dir="ltr">{{ item.dir }}</span>
      </button>
    </div>
    <div v-else class="fileMentionState" :role="index.error ? 'alert' : 'status'">
      <template v-if="index.loading"><component :is="spinnerIcon" :size="15" />正在读取工程文件…</template>
      <template v-else-if="index.error && !index.files.length">
        {{ index.error }}
        <actionButton size="small" @click="refresh">重试</actionButton>
      </template>
      <template v-else>{{ query ? "没有匹配的文件" : "工程里没有文件" }}</template>
    </div>
    <p v-if="note" class="fileMentionNote">{{ note }}</p>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, useId, watch } from "vue";
import { IconFileCode, IconPhoto } from "@tabler/icons-vue";
import { matchFiles, useFileIndex } from "./fileIndex";
import { mediaKindForPath, splitFilePath } from "./format";
import { useHost } from "./host";

// @ 文件引用浮层：外部内核（acpConversation.vue）与内置内核（经 HarnessAgentScope.fileMentionMenu 交给宿主输入框）共用。
// 输入框负责识别 @ 与插入文字，本组件只管取数、匹配与选择。
const props = defineProps<{
  directory?: string;
  /** @ 后面已输入的文字；`undefined` 时不显示。 */
  query?: string;
  /** 输入框的可编辑元素，用来告知读屏当前选中项。 */
  editor?: HTMLElement;
}>();
const emit = defineEmits<{
  /** `text` 为插入输入框的引用文字（工程相对路径，含空白时加引号）。 */
  select: [path: string, text: string];
  dismiss: [];
}>();

const maxRows = 50;
const { components: { spinnerIcon, actionButton } } = useHost();
const { index, refresh } = useFileIndex(() => props.directory ?? "");
const listId = useId();
const listRef = ref<HTMLElement>();
const activePath = ref("");

const matches = computed(() => (props.query === undefined ? { paths: [], total: 0 } : matchFiles(index.value.files, props.query, maxRows)));
const items = computed(() => matches.value.paths.map(path => ({ path, ...splitFilePath(path), icon: mediaKindForPath(path) ? IconPhoto : IconFileCode })));
const note = computed(() => {
  if (index.value.error && index.value.files.length) return "刷新失败，显示上次的结果";
  return index.value.truncated ? "文件较多，未全部收录" : "";
});
const activeIndex = computed(() => Math.max(0, matches.value.paths.indexOf(activePath.value)));

function select(path: string) {
  emit("select", path, /\s/.test(path) ? `@"${path}"` : `@${path}`);
}

/** 返回 `true` 表示按键已由浮层处理；没有可选的文件时只处理 Esc，回车照常发送。 */
function handleKeydown(event: KeyboardEvent): boolean {
  if (props.query === undefined || event.isComposing || event.keyCode === 229) return false;
  if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return false;
  const paths = matches.value.paths;
  if (event.key === "Escape") emit("dismiss");
  else if (!paths.length || !["ArrowDown", "ArrowUp", "Enter", "Tab"].includes(event.key)) return false;
  else if (event.key === "Enter" || event.key === "Tab") select(paths[activeIndex.value]!);
  else {
    const next = (activeIndex.value + (event.key === "ArrowDown" ? 1 : -1) + paths.length) % paths.length;
    activePath.value = paths[next]!;
    void nextTick(() => listRef.value?.children[next]?.scrollIntoView({ block: "nearest" }));
  }
  event.preventDefault();
  event.stopPropagation();
  return true;
}

watch(() => props.query !== undefined && props.directory, open => { if (open) void refresh(); }, { immediate: true });
watch(() => props.query, () => {
  activePath.value = "";
  if (listRef.value) listRef.value.scrollTop = 0;
});

function markEditor(active?: string) {
  if (active) {
    props.editor?.setAttribute("aria-controls", listId);
    props.editor?.setAttribute("aria-activedescendant", active);
  } else if (props.editor?.getAttribute("aria-controls") === listId) {
    props.editor.removeAttribute("aria-controls");
    props.editor.removeAttribute("aria-activedescendant");
  }
}
watch(() => (matches.value.paths.length ? `${listId}-${activeIndex.value}` : undefined), markEditor, { flush: "post" });
onBeforeUnmount(() => markEditor());

defineExpose({ handleKeydown });
</script>

<style scoped lang="scss">
.fileMentionMenu {
  position: absolute;
  right: 0;
  bottom: calc(100% + var(--uiSpace8));
  left: 0;
  z-index: 20;
  padding: var(--uiSpace6);
  border-radius: var(--uiRadiusLg);
  background: var(--uiGlassMenu);
  box-shadow: var(--uiShadowFloat);
  -webkit-backdrop-filter: blur(24px) saturate(160%);
  backdrop-filter: blur(24px) saturate(160%);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);

  .fileMentionList {
    max-height: 260px;
    overflow-y: auto;
    overscroll-behavior: contain;
  }

  .fileMentionItem {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    width: 100%;
    min-height: 30px;
    padding: var(--uiSpace4) var(--uiMenuItemPaddingX);
    border: 0;
    border-radius: var(--uiRadiusMd);
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: left;
    white-space: nowrap;
    cursor: pointer;

    &.active { background: var(--uiFillDefault); }

    .itemIcon {
      flex-shrink: 0;
      color: var(--uiTextTertiary);
    }

    .itemName, .itemDir {
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
    }

    .itemName { flex-shrink: 1; }

    .itemDir {
      flex-shrink: 2;
      color: var(--uiTextTertiary);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontCaption);
    }
  }

  .fileMentionState {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace8);
    min-height: 36px;
    color: var(--uiTextSecondary);
  }

  .fileMentionNote {
    margin: var(--uiSpace4) var(--uiMenuItemPaddingX) 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }
}
</style>
