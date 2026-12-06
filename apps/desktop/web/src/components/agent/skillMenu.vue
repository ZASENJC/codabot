<template>
  <div v-click-outside:[editor]="closeMenu" class="skillMenu" @keydown.capture="handleKeydown">
    <actionButton v-if="!hideTrigger" class="skillButton" iconOnly compactTouch :disabled="disabled" :aria-expanded="visible" :aria-controls="listId" aria-label="选择技能" title="选择技能" @click="visible ? closeMenu() : buttonVisible = true"><icon-book :size="16" aria-hidden="true" /></actionButton>
    <div v-if="visible" class="skillPopup">
      <div class="skillScroll">
        <div :id="listId" class="skillList" role="listbox" aria-label="技能指令" :aria-busy="loading">
          <div v-if="loading || loadError || !filteredSkills.length" class="skillStatus" role="status">{{ loading ? "正在加载技能…" : loadError || (skills.length ? "没有匹配的技能" : "暂无可用技能") }}</div>
          <button v-for="(skill, index) in filteredSkills" v-else :id="`${listId}-${index}`" :key="skill.name" class="skillItem" :class="{ active: index === activeIndex }" type="button" role="option" :aria-selected="index === activeIndex" @mouseenter="activeIndex = index" @focus="activeIndex = index" @mousedown.prevent @click="selectSkill(skill.name)">
            <span class="skillName"><icon-book :size="15" />/skill:{{ skill.name }}</span>
            <span class="skillDescription">{{ skill.description }}</span>
          </button>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, useId, watch } from "vue";
import axios from "axios";
import { IconBook } from "@tabler/icons-vue";
import { vClickOutside } from "@/lib/clickOutside";
import actionButton from "@/components/ui/actionButton.vue";

const props = defineProps<{ directory?: string; active: boolean; disabled: boolean; query?: string; editor?: HTMLElement; hideTrigger?: boolean }>();
const emit = defineEmits<{ select: [name: string]; dismiss: [] }>();
const listId = useId();
const buttonVisible = ref(false);
const visible = computed(() => props.active && !props.disabled && (buttonVisible.value || props.query !== undefined));
const skills = ref<{ name: string; description: string }[]>([]);
const loading = ref(false);
const loadError = ref("");
const activeIndex = ref(0);
const filteredSkills = computed(() => {
  const query = (props.query ?? "").toLowerCase();
  return skills.value.filter(skill => `skill:${skill.name} ${skill.description}`.toLowerCase().includes(query));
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

function selectSkill(name: string) {
  emit("select", name);
  closeMenu();
}

function handleKeydown(event: KeyboardEvent) {
  if (!visible.value || event.isComposing || event.keyCode === 229) return;
  if (event.key === "Tab" && (event.shiftKey || loading.value || loadError.value || !filteredSkills.value.length)) return closeMenu();
  if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
  if (!["ArrowUp", "ArrowDown", "Enter", "Tab", "Escape"].includes(event.key)) return;
  event.preventDefault();
  event.stopPropagation();
  if (event.key === "Escape") return closeMenu();
  if (loading.value || loadError.value || !filteredSkills.value.length) return;
  if (event.key === "ArrowUp" || event.key === "ArrowDown") {
    activeIndex.value = (activeIndex.value + (event.key === "ArrowDown" ? 1 : -1) + filteredSkills.value.length) % filteredSkills.value.length;
  } else selectSkill(filteredSkills.value[activeIndex.value]!.name);
}

watch(filteredSkills, () => { activeIndex.value = 0; });
watch([visible, activeIndex, filteredSkills, loading, loadError], async () => {
  await nextTick();
  const editor = props.editor?.querySelector('[role="textbox"]');
  if (visible.value) {
    editor?.setAttribute("aria-haspopup", "listbox");
    editor?.setAttribute("aria-expanded", "true");
    editor?.setAttribute("aria-controls", listId);
    if (!loading.value && !loadError.value && filteredSkills.value.length) {
      const id = `${listId}-${activeIndex.value}`;
      editor?.setAttribute("aria-activedescendant", id);
      document.getElementById(id)?.scrollIntoView({ block: "nearest" });
    } else editor?.removeAttribute("aria-activedescendant");
  } else if (editor?.getAttribute("aria-controls") === listId) {
    editor.setAttribute("aria-expanded", "false");
    editor.removeAttribute("aria-activedescendant");
  }
});

watch(visible, async (open, _previous, onCleanup) => {
  if (!open) return closeMenu();
  const controller = new AbortController();
  onCleanup(() => controller.abort());
  loading.value = true;
  loadError.value = "";
  try {
    const { data } = await axios.get("/api/agent/skills", {
      params: { directory: props.directory }, signal: controller.signal,
      headers: { "x-coda-workspace": "1" },
    });
    if (data.code !== 200) throw new Error(data.message || "加载技能失败");
    skills.value = data.data;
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
    box-shadow: var(--uiSurfaceRim), var(--uiShadowMenu);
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
