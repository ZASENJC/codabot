<template>
  <popoverPanel v-model:visible="open" :disabled="disabled" trigger="click" :placement="capsule ? 'top-start' : 'top-end'" :width="264" :offset="10" :popperStyle="{ padding: 'var(--uiSpace6)' }" popperClass="botPermissionPopper" panelLabel="权限模式">
    <template #reference>
      <actionButton
        class="permissionButton"
        :class="[mode, { capsule }]"
        :iconOnly="!capsule"
        compactTouch
        :disabled="disabled"
        :aria-label="`权限：${permissionModeLabels[mode].label}`"
        :title="`权限：${permissionModeLabels[mode].label}`"
        :aria-busy="saving">
        <!-- 18px 时盾牌外沿约 15px、线宽 1.5px，与旁边的上下文用量圆环一致。 -->
        <component :is="icons[mode]" :size="capsule ? 14 : 18" aria-hidden="true" />
        <span v-if="capsule" class="permissionCapsuleLabel">{{ permissionModeLabels[mode].label }}</span>
      </actionButton>
    </template>
    <div class="permissionMenu" role="radiogroup" aria-label="权限模式" @mouseleave="activeOption = undefined">
      <button
        v-for="item in permissionModes"
        :key="item"
        type="button"
        role="radio"
        class="permissionOption"
        :class="[item, { active: activeOption === item }]"
        :aria-checked="item === mode"
        :disabled="saving"
        @mouseenter="activeOption = item"
        @focus="activeOption = item"
        @click="choose(item)">
        <component :is="icons[item]" class="optionIcon" :size="16" aria-hidden="true" />
        <span class="optionText">
          <strong>{{ permissionModeLabels[item].label }}</strong>
          <span>{{ permissionModeLabels[item].description }}</span>
        </span>
        <icon-check v-if="item === mode" class="optionCheck" :size="16" aria-hidden="true" />
      </button>
    </div>
  </popoverPanel>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { IconCheck, IconShieldCheck, IconShieldOff, IconShieldQuestion } from "@tabler/icons-vue";
import { parsePermissionMode, permissionModeLabels, permissionModes, type PermissionMode } from "@coda/bot";
import actionButton from "@/components/ui/actionButton.vue";
import popoverPanel from "@/components/ui/popoverPanel.vue";
import { toast } from "@/components/ui/toast";
import { saveSettings, settings } from "@/stores/settings";
import { errorMessage } from "./botState";

// Coda 的权限模式：存在应用设置 botPermissionMode，所有 Coda 共用，服务端每次工具调用时读取，切换后下一次调用即生效。
const { disabled, capsule } = defineProps<{ disabled: boolean; capsule?: boolean }>();
const icons = { auto: IconShieldCheck, ask: IconShieldQuestion, full: IconShieldOff };
const open = ref(false);
const saving = ref(false);
const activeOption = ref<PermissionMode>();
const mode = computed(() => parsePermissionMode(settings.value.botPermissionMode));

watch(open, visible => {
  if (!visible) activeOption.value = undefined;
});

async function choose(value: PermissionMode) {
  open.value = false;
  if (value === mode.value || saving.value) return;
  saving.value = true;
  try {
    await saveSettings(() => ({ botPermissionMode: value }));
  } catch (error) {
    toast.error(errorMessage(error, "切换权限失败，请重试"));
  } finally {
    saving.value = false;
  }
}
</script>

<style lang="scss">
.agentConversation .messageInput .senderActions .permissionButton {
  width: 28px;
  height: 28px;
  flex-shrink: 0;
  margin: 0;
  padding: 0;
  border-radius: var(--uiRadiusFull);
  color: var(--uiTextSecondary);

  &.capsule {
    width: auto;
    height: 24px;
    gap: var(--uiSpace4);
    padding: 0 var(--uiSpace10);
    background: var(--uiFillSubtle);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);

    &:hover:not(:disabled) {
      background: var(--uiFillStrong);
      color: var(--uiTextPrimary);
    }

    .permissionCapsuleLabel {
      white-space: nowrap;
    }
  }

  &.full { color: var(--uiWarningIcon); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); }
  // 窄布局：不分屏时看视口，分屏时看分区宽度（codaPane 容器查询）。
  @media (max-width: 640px) {
    :where(:root:not(.moduleSplit)) &:not(.capsule) { width: 40px; height: 40px; }
  }

  @container codaPane (max-width: 640px) {
    &:not(.capsule) { width: 40px; height: 40px; }
  }
}

.botPermissionPopper .permissionMenu {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);

  .permissionOption {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace8);
    width: 100%;
    padding: var(--uiSpace8);
    border: none;
    border-radius: var(--uiRadiusMd);
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    text-align: left;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &[aria-checked="true"] { background: var(--uiFillSubtle); }
    &.active:not(:disabled) { background: var(--uiFillDefault); }
    &:focus-visible { outline: none; }
    &:disabled { opacity: 0.5; cursor: default; }

    .optionIcon { flex-shrink: 0; margin-top: 2px; color: var(--uiTextSecondary); }
    &.full .optionIcon { color: var(--uiWarningIcon); }
    .optionCheck { flex-shrink: 0; margin-top: 2px; color: var(--uiBrand); }

    .optionText {
      display: flex;
      flex: 1;
      flex-direction: column;
      gap: var(--uiSpace2);
      min-width: 0;

      strong { font-size: var(--uiFontBody); font-weight: 500; }
      span { color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); line-height: 1.5; }
    }
  }
}
</style>
