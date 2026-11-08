<template>
  <el-dialog v-model="visible" width="420px" alignCenter appendToBody destroyOnClose :closeOnClickModal="false" :closeOnPressEscape="!saving" :showClose="!saving" @closed="formApi = undefined">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge"><icon-settings aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">{{ plugin.displayName }}配置</span>
    </template>
    <component v-if="customConfig && configView" :is="configView" v-model="formValues" :disabled="!canManage || saving" :callAction="callAction" />
    <form-create v-else-if="!customConfig" v-model="formValues" v-model:api="formApi" :rule="formRules" :option="formOptions" />
    <el-alert v-if="configError" :title="configError" type="error" :closable="false" showIcon />
    <template #footer>
      <el-button :disabled="saving" @click="visible = false">取消</el-button>
      <el-button type="primary" :loading="saving" :disabled="!canManage || (customConfig ? !configView : !formApi)" @click="saveConfig">保存</el-button>
    </template>
  </el-dialog>
</template>

<script setup lang="ts">
import axios from "axios";
import { computed, ref, shallowRef, toRaw, watch, type Component } from "vue";
import { loadToolConfigComponent } from "@coda/tools-scaffold/client";
import formCreate, { type Api, type Options } from "../../formCreate";
import { ElMessage } from "element-plus";
import { IconSettings } from "@tabler/icons-vue";
import type { Plugin } from "./types";
import { extensionConfig, saveExtensionConfig } from "@/pages/workspace/panels/document/extensions";

const { plugin, canManage } = defineProps<{ plugin: Plugin; canManage: boolean }>();
const visible = defineModel<boolean>({ default: false });
const formApi = shallowRef<Api>();
const formRules = shallowRef<ReturnType<typeof formCreate.copyRules>>([]);
const formValues = ref<Record<string, unknown>>({});
const saving = ref(false);
const configError = ref("");
const formOptions = computed<Options>(() => ({ form: { labelPosition: "top", size: "small", disabled: saving.value }, submitBtn: false, resetBtn: false }));
const customConfig = computed(() => plugin.type === "tool" && !!plugin.configComponent);
const configView = shallowRef<Component>();

watch(() => [visible.value, plugin] as const, async (_, __, onCleanup) => {
  let cancelled = false;
  onCleanup(() => { cancelled = true; });
  if (!visible.value) return;
  formApi.value = undefined;
  configView.value = undefined;
  formRules.value = formCreate.copyRules(plugin.configRules ?? []);
  formValues.value = structuredClone(toRaw(plugin.config ?? {}));
  configError.value = "";
  if (customConfig.value) {
    try {
      const [component, latest] = await Promise.all([
        loadToolConfigComponent(plugin.name),
        canManage ? axios.get<{ code: number; data: { tools: Plugin[]; canManage: boolean }; message?: string }>("/api/tools/get", {
          headers: { "x-coda-workspace": "1" },
        }) : undefined,
      ]);
      if (cancelled) return;
      if (!component) throw new Error("工具配置界面不可用，请确认工具已启用");
      if (latest) {
        const tool = latest.data.data?.tools?.find(item => item.name === plugin.name);
        if (latest.data.code !== 200 || !latest.data.data.canManage || !tool) throw new Error("无法读取最新的工具配置");
        plugin.config = tool.config ?? {};
        formValues.value = structuredClone(toRaw(plugin.config));
      }
      configView.value = component;
    } catch (error) {
      if (!cancelled) configError.value = error instanceof Error ? error.message : "工具配置界面加载失败";
    }
  }
}, { immediate: true });

async function callAction(action: string, input?: Record<string, unknown>): Promise<unknown> {
  if (!canManage || saving.value) throw new Error("无法管理工具");
  const { data } = await axios.post("/api/tools/action", { name: plugin.name, action, input }, { headers: { "x-coda-workspace": "1" } });
  if (data.code !== 200) throw new Error(data.message || "工具管理操作失败");
  return data.data;
}

async function saveConfig() {
  if (!canManage || saving.value || (customConfig.value ? !configView.value : !formApi.value)) return;
  saving.value = true;
  configError.value = "";
  try {
    if (!customConfig.value && !(await formApi.value!.validate().catch(() => false))) return;
    const values = customConfig.value ? formValues.value : formApi.value!.formData();
    const path = plugin.type === "ext" ? "ext" : plugin.type === "node" ? "nodes" : "tools";
    if (plugin.type === "ext") {
      await saveExtensionConfig(plugin.name, values);
      plugin.config = extensionConfig(plugin.name);
    } else {
      const { data } = await axios.put(`/api/${path}/save`, { name: plugin.name, config: values }, { headers: { "x-coda-workspace": "1" } });
      if (data.code !== 200) throw new Error(data.message || "保存插件配置失败");
      plugin.config = data.data;
    }
    if (plugin.type === "node") window.dispatchEvent(new Event("coda:node-config-updated"));
    visible.value = false;
    ElMessage.success("插件配置已保存");
  } catch (error) {
    configError.value = axios.isAxiosError(error)
      ? error.response?.data?.message || "保存失败，请重试；当前填写的内容已保留"
      : error instanceof Error ? error.message : "保存失败，请重试";
  } finally { saving.value = false; }
}
</script>
