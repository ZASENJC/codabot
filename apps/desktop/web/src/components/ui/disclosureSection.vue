<template>
  <div class="disclosureSection" :class="{ open: isOpen, borderless }">
    <button
      :id="triggerId"
      type="button"
      class="trigger"
      :aria-expanded="isOpen"
      :aria-controls="panelId"
      @click="toggle">
      <span class="titleSlot">
        <slot name="title">{{ title }}</slot>
      </span>
      <icon-chevron-right class="chevron" :size="16" aria-hidden="true" />
    </button>
    <div
      :id="panelId"
      class="panel"
      role="region"
      :aria-labelledby="triggerId"
      :inert="!isOpen">
      <div class="panelInner">
        <slot />
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, useId } from "vue";
import { IconChevronRight } from "@tabler/icons-vue";

const props = withDefaults(defineProps<{
  open?: boolean;
  defaultOpen?: boolean;
  title?: string;
  borderless?: boolean;
}>(), {
  open: undefined,
  defaultOpen: false,
  borderless: false,
});

const emit = defineEmits<{
  "update:open": [value: boolean];
}>();

const id = useId();
const triggerId = `${id}-trigger`;
const panelId = `${id}-panel`;

const internalOpen = ref(props.defaultOpen);
const isOpen = computed(() => props.open ?? internalOpen.value);

function toggle() {
  const next = !isOpen.value;
  internalOpen.value = next;
  emit("update:open", next);
}
</script>

<style scoped lang="scss">
.disclosureSection {
  min-width: 0;

  &:not(.borderless) {
    border-top: 1px solid var(--uiBorderSubtle);
    border-bottom: 1px solid var(--uiBorderSubtle);
  }

  .trigger {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    box-sizing: border-box;
    width: 100%;
    min-height: 40px;
    padding: var(--uiSpace8) var(--uiSpace4);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    line-height: var(--uiLineBodySm);
    text-align: start;
    cursor: pointer;
    -webkit-user-select: none;
    user-select: none;
    touch-action: manipulation;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover {
      background: var(--uiFillSubtle);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiBrandTintStrong);
    }

    @media (max-width: 640px), (pointer: coarse) {
      min-height: 44px;
    }

    .titleSlot {
      flex: 1;
      min-width: 0;
    }

    .chevron {
      flex-shrink: 0;
      color: var(--uiTextTertiary);
      transition: transform var(--uiDurationBase) var(--uiEaseStandard);
    }
  }

  .panel {
    display: grid;
    grid-template-rows: 0fr;
    opacity: 0;
    transition: grid-template-rows var(--uiDurationSlow) var(--uiEaseOutExpo), opacity var(--uiDurationSlow) var(--uiEaseOutExpo);
  }

  .panelInner {
    overflow: hidden;
    min-height: 0;
  }

  &.open {
    .chevron {
      transform: rotate(90deg);
    }

    .panel {
      grid-template-rows: 1fr;
      opacity: 1;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .trigger,
    .trigger .chevron,
    .panel {
      transition: none;
    }
  }
}
</style>
