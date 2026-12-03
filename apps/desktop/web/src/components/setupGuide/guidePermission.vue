<template>
  <div class="guidePermission" role="radiogroup" aria-label="Coda 的权限模式" :aria-busy="saving">
    <label v-for="item in permissionModes" :key="item" class="permissionOption" :class="[item, { checked: item === mode }]">
      <input type="radio" name="setupGuidePermission" :value="item" :checked="item === mode" :disabled="saving" @change="choose(item)">
      <span class="optionIcon"><component :is="icons[item]" :size="20" aria-hidden="true" /></span>
      <span class="optionText">
        <strong>{{ permissionModeLabels[item].label }}<span v-if="item === defaultPermissionMode" class="recommend">推荐</span></strong>
        <span>{{ permissionModeLabels[item].description }}</span>
      </span>
      <icon-circle-check v-if="item === mode" class="optionCheck" :size="20" aria-hidden="true" />
    </label>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { toast } from "@/components/ui/toast";
import { IconCircleCheck, IconShieldCheck, IconShieldOff, IconShieldQuestion } from "@tabler/icons-vue";
import { defaultPermissionMode, parsePermissionMode, permissionModeLabels, permissionModes, type PermissionMode } from "@coda/bot";
import { saveSettings, settings } from "@/stores/settings";

// 与输入框旁的盾牌按钮（components/bot/permissionMode.vue）是同一项设置 botPermissionMode，所有 Coda 共用，下一次工具调用即生效。
const icons = { auto: IconShieldCheck, ask: IconShieldQuestion, full: IconShieldOff };
const saving = ref(false);
const mode = computed(() => parsePermissionMode(settings.value.botPermissionMode));

async function choose(value: PermissionMode) {
  if (value === mode.value || saving.value) return;
  saving.value = true;
  try {
    await saveSettings(() => ({ botPermissionMode: value }));
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "切换权限失败，请重试");
  } finally {
    saving.value = false;
  }
}
</script>

<style scoped lang="scss">
// 三种模式做成单选卡片（12px 圆角 + --uiSurfaceRim）：选中只换底板（品牌淡底），不加外框环（D15）。
.guidePermission {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace10);
  -webkit-user-select: none;
  user-select: none;

  .permissionOption {
    position: relative;
    display: flex;
    align-items: center;
    gap: var(--uiSpace12);
    padding: var(--uiSpace12) var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    box-shadow: var(--uiSurfaceRim);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    input {
      position: absolute;
      inset: 0;
      margin: 0;
      opacity: 0;
      cursor: inherit;
    }

    &:hover { background: var(--uiFillDefault); }
    &:focus-within { background: var(--uiFillStrong); }
    &.checked { background: var(--uiBrandTint); }
    &.checked:focus-within { background: var(--uiBrandTintStrong); }
    &:has(input:disabled) { cursor: default; }

    .optionIcon {
      display: grid;
      flex-shrink: 0;
      place-items: center;
      width: 36px;
      height: 36px;
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgElevated);
      box-shadow: var(--uiSurfaceRim);
      color: var(--uiTextSecondary);
    }

    &.full .optionIcon { color: var(--uiWarningIcon); }
    &.checked:not(.full) .optionIcon { color: var(--uiBrandText); }

    .optionText {
      display: flex;
      flex: 1;
      flex-direction: column;
      gap: var(--uiSpace4);
      min-width: 0;

      strong {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        font-weight: 600;
        line-height: var(--uiLineBodySm);
      }

      > span { color: var(--uiTextSecondary); font-size: var(--uiFontLabel); line-height: 1.6; }
    }

    .recommend {
      padding: 0 var(--uiSpace6);
      border-radius: var(--uiRadiusFull);
      background: var(--uiInfoTint);
      color: var(--uiInfoText);
      font-size: var(--uiFontCaption);
      font-weight: 600;
      line-height: var(--uiLineCaption);
    }

    .optionCheck { flex-shrink: 0; color: var(--uiBrand); }
  }
}
</style>
