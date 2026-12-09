<template>
  <div v-click-outside:[editor]="closeMenu" class="skillMenu" @keydown.capture="handleKeydown">
    <actionButton v-if="!hideTrigger" class="skillButton" iconOnly compactTouch :disabled="disabled" :aria-expanded="visible" :aria-controls="listId" aria-label="选择技能" title="选择技能" @click="visible ? closeMenu() : buttonVisible = true"><icon-book :size="16" aria-hidden="true" /></actionButton>
    <div v-if="visible" class="skillPopup">
      <div class="skillScroll">
        <div :id="listId" class="skillList" role="listbox" :aria-label="actions?.length ? '会话指令与技能' : '技能指令'">
          <button v-for="(item, index) in items" :id="`${listId}-${index}`" :key="item.key" class="skillItem" :class="{ active: index === activeIndex }" type="button" role="option" :aria-selected="index === activeIndex" @mouseenter="activeIndex = index" @focus="activeIndex = index" @mousedown.prevent @click="selectItem(item)">
            <span class="skillName"><icon-book :size="15" />{{ item.label }}<small v-if="item.action" class="skillDescription">桌面操作</small></span>
            <span class="skillDescription">{{ item.description }}</span>
          </button>
          <div v-if="loading || loadError || !items.length" class="skillStatus" role="status">{{ loading ? "正在加载技能…" : loadError || (skills.length || actions?.length ? "没有匹配项" : "暂无可用技能") }}</div>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, useId, watch } from "vue";
import type { SlashActionItem } from "@coda/contracts/agent/types";
import axios from "axios";
import { IconBook } from "@tabler/icons-vue";
import { vClickOutside } from "@/lib/clickOutside";
import actionButton from "@/components/ui/actionButton.vue";

const props = defineProps<{ directory?: string; active: boolean; disabled: boolean; query?: string; editor?: HTMLElement; hideTrigger?: boolean; actions?: readonly SlashActionItem[] }>();
const emit = defineEmits<{ select: [name: string]; action: [item: SlashActionItem]; dismiss: [] }>();
const listId = useId();
const buttonVisible = ref(false);
const visible = computed(() => props.active && !props.disabled && (buttonVisible.value || props.query !== undefined));
const skills = ref<{ name: string; description: string }[]>([]);
const loading = ref(false);
const loadError = ref("");
const activeIndex = ref(0);
type MenuItem = { key: string; name: string; label: string; description: string; action?: SlashActionItem };
const items = computed<MenuItem[]>(() => {
  const query = (props.query ?? "").toLowerCase();
  const actions = (props.actions ?? [])
    .filter(item => `${item.name} ${item.title} ${item.description} ${item.keywords}`.toLowerCase().includes(query))
    .map(action => ({ key: `action:${action.name}`, name: action.name, label: `/${action.name}`, description: action.title, action }));
  const matches = skills.value
    .filter(skill => `skill:${skill.name} ${skill.description}`.toLowerCase().includes(query))
    .map(skill => ({ key: `skill:${skill.name}`, name: skill.name, label: `/skill:${skill.name}`, description: skill.description }));
  return [...actions, ...matches];
});

function openMenu() {
  if (props.disabled || !props.active) return;
  buttonVisible.value = true;
}

function closeMenu() {
  if (!buttonVisible.value && props.query === undefined) return;
  buttonVisible.value = false;
  emit("dismiss");
}

function selectItem(item: MenuItem) {
  if (item.action) emit("action", item.action);
  else emit("select", item.name);
  closeMenu();
}

function handleKeydown(event: KeyboardEvent) {
  if (!visible.value || event.isComposing || event.keyCode === 229) return;
  if (event.key === "Tab" && (event.shiftKey || !items.value.length)) return closeMenu();
  if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
  if (!["ArrowUp", "ArrowDown", "Enter", "Tab", "Escape"].includes(event.key)) return;
  event.preventDefault();
  event.stopPropagation();
  if (event.key === "Escape") return closeMenu();
  if (!items.value.length) return;
  if (event.key === "ArrowUp" || event.key === "ArrowDown") {
    activeIndex.value = (activeIndex.value + (event.key === "ArrowDown" ? 1 : -1) + items.value.length) % items.value.length;
  } else selectItem(items.value[activeIndex.value]!);
}

watch(() => [props.query, props.directory], () => { activeIndex.value = 0; });
watch(items, list => { activeIndex.value = Math.min(activeIndex.value, Math.max(0, list.length - 1)); });
watch([visible, activeIndex, items], async () => {
  await nextTick();
  const editor = props.editor?.querySelector('[role="textbox"]');
  if (visible.value) {
    editor?.setAttribute("aria-haspopup", "listbox");
    editor?.setAttribute("aria-expanded", "true");
    editor?.setAttribute("aria-controls", listId);
    if (items.value.length) {
      const id = `${listId}-${activeIndex.value}`;
      editor?.setAttribute("aria-activedescendant", id);
      document.getElementById(id)?.scrollIntoView({ block: "nearest" });
    } else editor?.removeAttribute("aria-activedescendant");
  } else if (editor?.getAttribute("aria-controls") === listId) {
    editor.setAttribute("aria-expanded", "false");
    editor.removeAttribute("aria-activedescendant");
  }
});

watch([visible, () => props.directory], async ([open, directory], _previous, onCleanup) => {
  if (!open) return closeMenu();
  const controller = new AbortController();
  onCleanup(() => controller.abort());
  skills.value = [];
  loading.value = true;
  loadError.value = "";
  try {
    const { data } = await axios.get("/api/agent/skills", {
      params: { directory }, signal: controller.signal,
      headers: { "x-coda-workspace": "1" },
    });
    if (data.code !== 200) throw new Error(data.message || "加载技能失败");
    if (!controller.signal.aborted) skills.value = data.data;
  } catch (error) {
    if (!axios.isCancel(error)) loadError.value = "加载技能失败，请重新打开重试";
  } finally {
    if (!controller.signal.aborted) loading.value = false;
  }
});

defineExpose({ handleKeydown, openMenu, closeMenu });
</script>

<style lang="scss" scoped>
.skillMenu {
  flex-shrink: 0;

  .skillButton {
    width: 24px;
    height: 24px;
    padding: 0;
  }

  .skillPopup {
    position: absolute;
    z-index: var(--uiZPopover);
    right: 0;
    bottom: calc(100% + var(--uiSpace8));
    left: 0;
    padding: var(--uiSpace6);
    border-radius: var(--uiRadiusLg);
    background: var(--uiGlassMenu);
    box-shadow: var(--uiShadowFloat);
    -webkit-backdrop-filter: blur(24px) saturate(160%);
    backdrop-filter: blur(24px) saturate(160%);

    .skillScroll {
      max-height: 260px;
      overflow-y: auto;
      overscroll-behavior: contain;
    }

    .skillList {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
    }

    .skillStatus {
      padding: var(--uiSpace12);
      color: var(--uiTextSecondary);
    }

    .skillItem {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace4);
      width: 100%;
      padding: var(--uiSpace8) var(--uiMenuItemPaddingX);
      border: none;
      border-radius: var(--uiRadiusMd);
      background: transparent;
      color: var(--uiTextPrimary);
      font: inherit;
      text-align: left;
      overflow-wrap: anywhere;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &.active {
        background: var(--uiFillDefault);
      }

      &:focus-visible {
        outline: none;
      }

      .skillName {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);
      }

      .skillDescription {
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
      }
    }
  }
}
</style>
