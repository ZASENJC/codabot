<template>
  <modalDialog v-model="visible" class="workDialog" width="520px" alignCenter destroyOnClose :closeOnClickModal="false" :closeOnPressEscape="!form?.busy" :showClose="!form?.busy" :beforeClose="handleBeforeClose">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="info"><icon-settings aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">{{ plugin.displayName }}配置</span>
    </template>
    <pluginConfigForm ref="form" :plugin="plugin" :canManage="canManage" @saved="visible = false" />
    <template #footer>
      <actionButton variant="secondary" size="medium" compactTouch :disabled="form?.busy" @click="requestClose">取消</actionButton>
      <actionButton variant="ink" size="medium" compactTouch :loading="form?.saving" :disabled="!canManage || form?.busy || !form?.ready" @click="form?.save()">保存</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { defineAsyncComponent, useTemplateRef } from "vue";
import { IconSettings } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import type pluginConfigFormComponent from "./pluginConfigForm.vue";
import type { Plugin } from "./types";

const { plugin, canManage } = defineProps<{ plugin: Plugin; canManage: boolean }>();
const visible = defineModel<boolean>({ default: false });
const pluginConfigForm = defineAsyncComponent(() => import("./pluginConfigForm.vue"));
const form = useTemplateRef<InstanceType<typeof pluginConfigFormComponent>>("form");

async function requestClose() {
  try {
    await form.value?.prepareClose();
    visible.value = false;
  } catch {
    // 错误已显示在表单内，保留窗口。
  }
}

function handleBeforeClose(done: () => void) {
  void requestClose().then(() => { if (!visible.value) done(); });
}
</script>
