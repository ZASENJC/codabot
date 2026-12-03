<template>
  <modalDialog
    v-model="visible"
    class="workDialog moduleSettingsDialog"
    width="640px"
    alignCenter
    destroyOnClose>
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="info"><icon-settings aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">{{ dialogTitle }}</span>
      <p v-if="activeEntry?.subtitle" class="dialogSubtitle">{{ activeEntry.subtitle }}</p>
    </template>
    <div v-if="activeEntry" class="moduleSettingsBody">
      <component :is="activeEntry.component" v-if="activeEntry.component" v-bind="activeEntry.needsVisible ? { visible } : {}" />
      <div v-else class="moduleSettingsEmpty">
        <span class="emptyIcon" aria-hidden="true">
          <icon-adjustments-horizontal :size="20" />
        </span>
        <div class="emptyTitle">{{ activeEntry.emptyTitle }}</div>
        <p v-if="activeEntry.emptyDesc" class="emptyDesc">{{ activeEntry.emptyDesc }}</p>
      </div>
    </div>
    <template #footer>
      <actionButton :variant="activeEntry?.hasOwnSave ? 'secondary' : 'ink'" size="medium" compactTouch @click="visible = false">{{ activeEntry?.hasOwnSave ? "关闭" : "完成" }}</actionButton>
    </template>
  </modalDialog>
</template>

<script lang="ts">
import { defineAsyncComponent, type Component } from "vue";

export type ManagedModuleId = "work" | "harness" | "science";

type ModuleSettingsEntry = {
  subtitle: string;
  component?: Component;
  needsVisible?: boolean;
  hasOwnSave?: boolean;
  emptyTitle?: string;
  emptyDesc?: string;
};

// 各模块弹窗配置注册表：仅挂入实际 `component` 的模块在「设置 → 模块」展示「设置」按钮，后续新增面板只需挂入对应 component。
const moduleSettingsRegistry: Record<ManagedModuleId, ModuleSettingsEntry> = {
  work: {
    subtitle: "管理功能视图、画布与连线、节点菜单与快捷键。",
    component: defineAsyncComponent(() => import("./general/index.vue")),
  },
  harness: {
    subtitle: "管理 Coda Harness 模块选项。",
    emptyTitle: "暂无可配置的模块选项",
    emptyDesc: "Coda Harness 当前无需额外全局配置，项目目录与模型切换可直接在 Harness 页面内操作。",
  },
  science: {
    subtitle: "管理 OCR 识别引擎、中文基础审校与三审三校模型配置。",
    component: defineAsyncComponent(() => import("./ocr.vue")),
    needsVisible: true,
    hasOwnSave: true,
  },
};

export function hasModuleSettings(id: ManagedModuleId): boolean {
  return Boolean(moduleSettingsRegistry[id]?.component);
}
</script>

<script setup lang="ts">
import { computed } from "vue";
import { IconAdjustmentsHorizontal, IconSettings } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";

const props = defineProps<{
  moduleId?: ManagedModuleId;
  displayName?: string;
}>();

const visible = defineModel<boolean>({ default: false });

const activeEntry = computed(() => (props.moduleId ? moduleSettingsRegistry[props.moduleId] : undefined));
const dialogTitle = computed(() => (props.displayName ? `${props.displayName} 设置` : "模块设置"));
</script>

<style lang="scss" scoped>
.moduleSettingsBody {
  display: flex;
  flex-direction: column;
  min-width: 0;

  .moduleSettingsEmpty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace24) var(--uiSpace20);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    box-shadow: var(--uiSurfaceRim);
    text-align: center;

    .emptyIcon {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      width: 40px;
      height: 40px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
    }

    .emptyTitle {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBody);
      font-weight: 500;
      line-height: var(--uiLineBody);
    }

    .emptyDesc {
      max-width: 440px;
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
    }
  }
}
</style>

<style lang="scss">
.moduleSettingsDialog.modalDialogPanel {
  &,
  * {
    scrollbar-width: none;
  }

  *::-webkit-scrollbar,
  &::-webkit-scrollbar {
    display: none;
  }
}
</style>
