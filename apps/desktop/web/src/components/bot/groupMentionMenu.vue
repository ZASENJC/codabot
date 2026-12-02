<template>
  <teleport to="body">
    <div
      v-if="visible"
      ref="popupElement"
      class="groupMentionOverlay"
      :style="popupStyle"
      @keydown.capture="handleKeydown">
      <div
        :id="listId"
        ref="listElement"
        class="groupMentionList"
        role="listbox"
        aria-label="群聊成员"
        :style="{ maxHeight: `${popupHeight}px` }">
        <button
          v-for="(item, index) in filteredMembers"
          :id="`${listId}-${index}`"
          :key="item.file"
          :ref="element => setItemRef(index, element)"
          type="button"
          role="option"
          class="groupMentionItem"
          :class="{ active: index === activeIndex }"
          :aria-selected="index === activeIndex"
          :title="`${item.name} (${item.storeId})`"
          @mouseenter="activeIndex = index"
          @focus="activeIndex = index"
          @mousedown.prevent
          @click="chooseMember(item)">
          <botAvatar :file="item.file" :size="22" />
          <span class="memberName">{{ item.name }}</span>
          <span class="memberId">{{ item.storeId }}</span>
        </button>
      </div>
    </div>
  </teleport>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, useId, watch, type CSSProperties } from "vue";
import type { GroupMentionMember } from "@/components/agent/scope";
import botAvatar from "./botAvatar.vue";

const props = defineProps<{
  members: GroupMentionMember[];
  active: boolean;
  disabled: boolean;
  query?: string;
  editor?: HTMLElement;
}>();
const emit = defineEmits<{
  select: [member: GroupMentionMember, insertText: string];
  dismiss: [];
}>();

const listId = useId();
const popupElement = ref<HTMLElement>();
const listElement = ref<HTMLElement>();
const itemRefs = ref<(HTMLButtonElement | null)[]>([]);
const activeIndex = ref(0);
const popupHeight = ref(260);
const popupStyle = ref<CSSProperties>({});

const duplicateNames = computed(() => {
  const counts = new Map<string, number>();
  for (const item of props.members) {
    const key = item.name.trim().toLowerCase();
    counts.set(key, (counts.get(key) ?? 0) + 1);
  }
  return new Set([...counts.entries()].filter(([, count]) => count > 1).map(([key]) => key));
});

const filteredMembers = computed(() => {
  const rawQuery = (props.query ?? "").trim().toLowerCase();
  if (!rawQuery) return props.members;
  const rank = (item: GroupMentionMember) => {
    const lowerName = item.name.toLowerCase();
    const lowerId = item.storeId.toLowerCase();
    const shortId = lowerId.startsWith("cd-") ? lowerId.slice(3) : lowerId;
    if (lowerName === rawQuery || lowerId === rawQuery) return 0;
    if (lowerName.startsWith(rawQuery) || lowerId.startsWith(rawQuery) || shortId.startsWith(rawQuery)) return 1;
    if (lowerName.includes(rawQuery) || lowerId.includes(rawQuery)) return 2;
    return -1;
  };
  return props.members
    .map((item, order) => ({ item, rank: rank(item), order }))
    .filter(entry => entry.rank >= 0)
    .sort((left, right) => left.rank - right.rank || left.order - right.order)
    .map(entry => entry.item);
});

const visible = computed(() =>
  props.active && !props.disabled && props.query !== undefined && filteredMembers.value.length > 0,
);

function setItemRef(index: number, element: unknown) {
  itemRefs.value[index] = element instanceof HTMLButtonElement ? element : null;
}

function closeMenu() {
  if (props.query === undefined) return;
  emit("dismiss");
}

function buildInsertText(member: GroupMentionMember): string {
  if (duplicateNames.value.has(member.name.trim().toLowerCase())) {
    return `@${member.name}(${member.storeId}) `;
  }
  return `@${member.name} `;
}

function chooseMember(member: GroupMentionMember) {
  emit("select", member, buildInsertText(member));
}

function scrollActiveIntoView() {
  itemRefs.value[activeIndex.value]?.scrollIntoView({ block: "nearest" });
}

function handleKeydown(event: KeyboardEvent): boolean {
  if (!visible.value || event.isComposing || event.keyCode === 229 || event.ctrlKey || event.metaKey || event.altKey) {
    return false;
  }
  if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    closeMenu();
    return true;
  }
  if (event.shiftKey) return false;
  const list = filteredMembers.value;
  if (!list.length) return false;
  if (event.key === "Enter" || event.key === "Tab") {
    const picked = list[activeIndex.value] ?? list[0];
    if (!picked) return false;
    event.preventDefault();
    event.stopPropagation();
    chooseMember(picked);
    return true;
  }
  if (event.key === "ArrowDown" || event.key === "ArrowUp") {
    event.preventDefault();
    event.stopPropagation();
    const step = event.key === "ArrowDown" ? 1 : -1;
    activeIndex.value = (activeIndex.value + step + list.length) % list.length;
    void nextTick(scrollActiveIntoView);
    return true;
  }
  return false;
}

watch(filteredMembers, (items, previous) => {
  const previousFile = previous?.[activeIndex.value]?.file;
  const retained = previousFile ? items.findIndex(item => item.file === previousFile) : -1;
  activeIndex.value = retained >= 0 ? retained : 0;
});

watch([visible, () => props.editor], ([open, editor], _previous, onCleanup) => {
  if (!open || !editor) return;
  const anchor = editor.closest(".messageInput") ?? editor;
  function updatePosition() {
    const bounds = anchor.getBoundingClientRect();
    const above = Math.max(0, bounds.top - 18);
    const below = Math.max(0, window.innerHeight - bounds.bottom - 18);
    const openBelow = above < 180 && below > above;
    const available = Math.max(120, openBelow ? below : above);
    const width = Math.min(Math.max(260, Math.min(bounds.width, 460)), Math.max(0, window.innerWidth - 24));
    popupHeight.value = Math.min(260, available);
    popupStyle.value = {
      width: `${width}px`,
      left: `${Math.max(12, Math.min(bounds.left, window.innerWidth - width - 12))}px`,
      top: openBelow ? `${bounds.bottom + 6}px` : "auto",
      bottom: openBelow ? "auto" : `${window.innerHeight - bounds.top + 6}px`,
    };
  }
  function handleOutsidePointerDown(event: PointerEvent) {
    const target = event.target;
    if (!(target instanceof Node)) return;
    if (popupElement.value?.contains(target) || editor?.contains(target)) return;
    closeMenu();
  }
  const observer = new ResizeObserver(updatePosition);
  for (const target of [anchor, editor.closest(".agentConversation")]) {
    if (target) observer.observe(target);
  }
  window.addEventListener("resize", updatePosition);
  window.addEventListener("scroll", updatePosition, true);
  document.addEventListener("pointerdown", handleOutsidePointerDown, true);
  updatePosition();
  onCleanup(() => {
    observer.disconnect();
    window.removeEventListener("resize", updatePosition);
    window.removeEventListener("scroll", updatePosition, true);
    document.removeEventListener("pointerdown", handleOutsidePointerDown, true);
  });
}, { flush: "post" });

function clearEditorAria(editorElement?: Element | null) {
  if (!editorElement || editorElement.getAttribute("aria-controls") !== listId) return;
  editorElement.removeAttribute("aria-haspopup");
  editorElement.removeAttribute("aria-expanded");
  editorElement.removeAttribute("aria-controls");
  editorElement.removeAttribute("aria-activedescendant");
}

watch([visible, filteredMembers, activeIndex], async () => {
  await nextTick();
  const textbox = props.editor?.querySelector('[role="textbox"]');
  if (!textbox) return;
  if (visible.value) {
    textbox.setAttribute("aria-haspopup", "listbox");
    textbox.setAttribute("aria-expanded", "true");
    textbox.setAttribute("aria-controls", listId);
    const optionId = `${listId}-${activeIndex.value}`;
    if (document.getElementById(optionId)) textbox.setAttribute("aria-activedescendant", optionId);
    else textbox.removeAttribute("aria-activedescendant");
  } else {
    clearEditorAria(textbox);
  }
});

onBeforeUnmount(() => {
  clearEditorAria(props.editor?.querySelector('[role="textbox"]'));
});

defineExpose({ handleKeydown, closeMenu });
</script>

<style scoped lang="scss">
.groupMentionOverlay {
  position: fixed;
  z-index: var(--uiZPopover);

  .groupMentionList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    box-sizing: border-box;
    padding: var(--uiSpace6);
    overflow-y: auto;
    overscroll-behavior: contain;
    border-radius: var(--uiRadiusLg);
    background: var(--uiGlassMenu);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowMenu);
    -webkit-backdrop-filter: blur(24px) saturate(160%);
    backdrop-filter: blur(24px) saturate(160%);

    .groupMentionItem {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      width: 100%;
      min-height: 36px;
      box-sizing: border-box;
      padding: var(--uiSpace6) var(--uiMenuItemPaddingX);
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: transparent;
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      text-align: start;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      @media (max-width: 640px), (hover: none) and (pointer: coarse) {
        min-height: 44px;
      }

      &.active {
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);

        .memberId {
          color: var(--uiTextSecondary);
        }
      }

      &:focus-visible {
        outline: none;
      }

      .memberName {
        flex: 0 0 auto;
        max-width: 55%;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .memberId {
        flex: 0 1 auto;
        min-width: 0;
        margin-inline-start: auto;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
        color: var(--uiTextTertiary);
        font-family: var(--uiFontMono);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
      }
    }
  }
}
</style>
