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
      <component :is="activeEntry.component" v-bind="activeEntry.needsVisible ? { visible } : {}" />
    </div>
    <template #footer>
      <actionButton :variant="activeEntry?.hasOwnSave ? 'secondary' : 'ink'" size="medium" compactTouch @click="visible = false">{{ activeEntry?.hasOwnSave ? "关闭" : "完成" }}</actionButton>
    </template>
  </modalDialog>
</template>

<script lang="ts">
import { defineAsyncComponent, type Component } from "vue";

export type ManagedModuleId = "work" | "harness" | "science" | "news";

type ModuleSettingsEntry = {
  subtitle: string;
  component: Component;
  needsVisible?: boolean;
  hasOwnSave?: boolean;
};

// 各模块弹窗配置注册表：仅挂入已实现设置面板的模块在「设置 → 模块」展示「设置」按钮，后续新增面板只需在此补全。
const moduleSettingsRegistry: Partial<Record<ManagedModuleId, ModuleSettingsEntry>> = {
  work: {
    subtitle: "管理功能视图、画布与连线、节点菜单（画布快捷键在「设置 → 通用 → 快捷键」）。",
    component: defineAsyncComponent(() => import("./general/index.vue")),
  },
  harness: {
    subtitle: "管理远程联调「智能允许」用的判断模型。",
    component: defineAsyncComponent(() => import("./harness.vue")),
  },
  news: {
    subtitle: "管理 Coda News 在其他页面的显示方式。",
    component: defineAsyncComponent(() => import("./news.vue")),
  },
  science: {
    subtitle: "管理 OCR 识别引擎、中文基础审校与三审三校模型配置。",
    component: defineAsyncComponent(() => import("./ocr.vue")),
    needsVisible: true,
    hasOwnSave: true,
  },
};

export function hasModuleSettings(id: ManagedModuleId): boolean {
  return Boolean(moduleSettingsRegistry[id]);
}
</script>

<script setup lang="ts">
import { computed } from "vue";
import { IconSettings } from "@tabler/icons-vue";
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
}
</style>
