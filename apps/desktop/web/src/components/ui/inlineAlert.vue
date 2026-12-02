<template>
  <div class="inlineAlert" :class="type" :role="role">
    <component :is="statusIcon" v-if="showIcon" class="alertIcon" :size="16" aria-hidden="true" />
    <div class="alertBody">
      <p v-if="title" class="alertTitle">{{ title }}</p>
      <div v-if="$slots.default" class="alertContent">
        <slot />
      </div>
    </div>
    <button
      v-if="closable"
      type="button"
      class="closeButton"
      aria-label="关闭提示"
      @click="emit('close')">
      <icon-x :size="14" aria-hidden="true" />
    </button>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconAlertCircle, IconAlertTriangle, IconCircleCheck, IconInfoCircle, IconX } from "@tabler/icons-vue";

const props = withDefaults(defineProps<{
  type?: "error" | "warning" | "success" | "info";
  title?: string;
  closable?: boolean;
  showIcon?: boolean;
}>(), {
  type: "info",
  closable: false,
  showIcon: false,
});

const emit = defineEmits<{
  close: [];
}>();

const statusIcons = {
  error: IconAlertCircle,
  warning: IconAlertTriangle,
  success: IconCircleCheck,
  info: IconInfoCircle,
} as const;

const role = computed(() => (props.type === "error" || props.type === "warning" ? "alert" : "status"));
const statusIcon = computed(() => statusIcons[props.type]);
</script>

<style scoped lang="scss">
.inlineAlert {
  --alertBg: var(--uiInfoTint);
  --alertText: var(--uiInfoText);
  --alertIcon: var(--uiInfoIcon);

  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace8);
  box-sizing: border-box;
  width: 100%;
  padding: var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--alertBg);
  color: var(--alertText);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  &.error {
    --alertBg: var(--uiDangerTint);
    --alertText: var(--uiDangerText);
    --alertIcon: var(--uiDangerIcon);
  }

  &.warning {
    --alertBg: var(--uiWarningTint);
    --alertText: var(--uiWarningText);
    --alertIcon: var(--uiWarningIcon);
  }

  &.success {
    --alertBg: var(--uiSuccessTint);
    --alertText: var(--uiSuccessText);
    --alertIcon: var(--uiSuccessIcon);
  }

  .alertIcon {
    flex-shrink: 0;
    margin-top: 2px;
    color: var(--alertIcon);
  }

  .alertBody {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: var(--uiSpace8);
    min-width: 0;
  }

  .alertTitle {
    margin: 0;
    word-break: break-word;
  }

  .alertContent {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
  }

  .closeButton {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    width: var(--uiSpace24);
    height: var(--uiSpace24);
    margin: -2px -4px -2px 0;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--alertText);
    cursor: pointer;
    touch-action: manipulation;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover {
      background: var(--uiFillDefault);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFillStrong);
    }

    &:active {
      background: var(--uiFillStrong);
    }

    @media (max-width: 640px), (pointer: coarse) {
      &::before {
        position: absolute;
        top: 50%;
        left: 50%;
        width: max(100%, 44px);
        height: max(100%, 44px);
        transform: translate(-50%, -50%);
        content: "";
      }
    }

    @media (prefers-reduced-motion: reduce) {
      transition: none;
    }
  }
}
</style>
