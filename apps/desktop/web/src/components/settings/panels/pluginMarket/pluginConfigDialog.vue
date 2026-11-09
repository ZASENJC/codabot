<template>
  <el-dialog v-model="visible" width="420px" alignCenter appendToBody destroyOnClose :closeOnClickModal="false" :closeOnPressEscape="!busy" :showClose="!busy" :beforeClose="handleBeforeClose" @closed="formApi = undefined">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge"><icon-settings aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">{{ plugin.displayName }}配置</span>
    </template>
    <component v-if="customConfig && configView" ref="configInstance" :is="configView" v-model="formValues" :disabled="!canManage || busy" :callAction="boundCallAction" />
    <form-create v-else-if="!customConfig" v-model="formValues" v-model:api="formApi" :rule="formRules" :option="formOptions" />
    <el-alert v-if="configError" :title="configError" type="error" :closable="false" showIcon />
    <template #footer>
      <el-button :loading="closing" :disabled="busy" @click="requestClose">取消</el-button>
      <el-button type="primary" :loading="saving" :disabled="!canManage || busy || (customConfig ? !configView : !formApi)" @click="saveConfig">保存</el-button>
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

type ConfigComponentExpose = { prepareClose?: () => Promise<void> };
const pluginQueues = new Map<string, Promise<unknown>>();
function enqueuePluginTask<T>(key: string, task: () => Promise<T>): Promise<T> {
  const prev = pluginQueues.get(key) ?? Promise.resolve();
  const next = prev.catch(() => {}).then(task);
  const tracked = next.catch(() => {}).finally(() => {
    if (pluginQueues.get(key) === tracked) pluginQueues.delete(key);
  });
  pluginQueues.set(key, tracked);
  return next;
}

const { plugin, canManage } = defineProps<{ plugin: Plugin; canManage: boolean }>();
const visible = defineModel<boolean>({ default: false });
const formApi = shallowRef<Api>();
const formRules = shallowRef<ReturnType<typeof formCreate.copyRules>>([]);
const formValues = ref<Record<string, unknown>>({});
const saving = ref(false);
const closing = ref(false);
const busy = computed(() => saving.value || closing.value);
const configError = ref("");
const formOptions = computed<Options>(() => ({ form: { labelPosition: "top", size: "small", disabled: busy.value }, submitBtn: false, resetBtn: false }));
const customConfig = computed(() => plugin.type === "tool" && !!plugin.configComponent);
const configView = shallowRef<Component>();
const configInstance = shallowRef<ConfigComponentExpose>();
const boundCallAction = ref<(action: string, input?: Record<string, unknown>) => Promise<unknown>>(() => Promise.reject(new Error("无法管理工具")));

watch(() => [visible.value, plugin] as const, async (_, __, onCleanup) => {
  let cancelled = false;
  onCleanup(() => { cancelled = true; });
  if (!visible.value) return;
  const targetName = plugin.name;
  const targetKey = `${plugin.type}:${targetName}`;
  boundCallAction.value = (action: string, input?: Record<string, unknown>) => {
    if (!canManage) return Promise.reject(new Error("无法管理工具"));
    return enqueuePluginTask(targetKey, async () => {
      const { data } = await axios.post("/api/tools/action", { name: targetName, action, input }, { headers: { "x-coda-workspace": "1" } });
      if (data.code !== 200) throw new Error(data.message || "工具管理操作失败");
      return data.data;
    });
  };
  formApi.value = undefined;
  configView.value = undefined;
  configInstance.value = undefined;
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

async function requestClose() {
  if (busy.value) return;
  closing.value = true;
  configError.value = "";
  try {
    await configInstance.value?.prepareClose?.();
    visible.value = false;
  } catch (error) {
    configError.value = axios.isAxiosError(error)
      ? error.response?.data?.message || "关闭配置窗口失败，请重试"
      : error instanceof Error ? error.message : "关闭配置窗口失败，请重试";
  } finally {
    closing.value = false;
  }
}

function handleBeforeClose(done: () => void) {
  if (busy.value) return;
  void requestClose().then(() => { if (!visible.value) done(); });
}

async function saveConfig() {
  if (!canManage || busy.value || (customConfig.value ? !configView.value : !formApi.value)) return;
  saving.value = true;
  configError.value = "";
  const targetPlugin = plugin;
  const targetKey = `${targetPlugin.type}:${targetPlugin.name}`;
  try {
    if (!customConfig.value && !(await formApi.value!.validate().catch(() => false))) return;
    await configInstance.value?.prepareClose?.();
    const values = customConfig.value ? formValues.value : formApi.value!.formData();
    const path = targetPlugin.type === "ext" ? "ext" : targetPlugin.type === "node" ? "nodes" : "tools";
    if (targetPlugin.type === "ext") {
      await saveExtensionConfig(targetPlugin.name, values);
      targetPlugin.config = extensionConfig(targetPlugin.name);
    } else {
      const { data } = await enqueuePluginTask(targetKey, () =>
        axios.put(`/api/${path}/save`, { name: targetPlugin.name, config: values }, { headers: { "x-coda-workspace": "1" } }),
      );
      if (data.code !== 200) throw new Error(data.message || "保存插件配置失败");
      targetPlugin.config = data.data;
    }
    if (targetPlugin.type === "node") window.dispatchEvent(new Event("coda:node-config-updated"));
    visible.value = false;
    ElMessage.success("插件配置已保存");
  } catch (error) {
    configError.value = axios.isAxiosError(error)
      ? error.response?.data?.message || "保存失败，请重试；当前填写的内容已保留"
      : error instanceof Error ? error.message : "保存失败，请重试";
  } finally { saving.value = false; }
}
</script>
