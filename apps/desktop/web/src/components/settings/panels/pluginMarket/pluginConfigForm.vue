<template>
  <div class="pluginConfigForm">
    <div v-if="loading" class="loadingHint" role="status" aria-busy="true">正在加载配置表单…</div>
    <component v-else-if="customConfig && configView" ref="configInstance" :is="configView" v-model="formValues" :disabled="!canManage || busy" :callAction="boundCallAction" />
    <component v-else-if="!customConfig && formCreateComponent" :is="formCreateComponent" v-model="formValues" v-model:api="formApi" :rule="formRules" :option="formOptions" />
    <inlineAlert v-if="configError" :title="configError" type="error" showIcon />
  </div>
</template>

<script setup lang="ts">
import axios from "axios";
import { computed, markRaw, ref, shallowRef, toRaw, watch, type Component } from "vue";
import { loadFormCreate, type Api, type FormCreate, type Options } from "../../formCreate";
import { hasBuiltinToolConfigComponent, loadBuiltinToolConfigComponent } from "@/components/builtinTools/registry";
import { toast } from "@/components/ui/toast";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import type { Plugin } from "./types";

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
const emit = defineEmits<{ saved: [] }>();
const formApi = shallowRef<Api>();
const formCreateComponent = shallowRef<Component>();
const formRules = shallowRef<ReturnType<FormCreate["copyRules"]>>([]);
const formValues = ref<Record<string, unknown>>({});
const loading = ref(false);
const saving = ref(false);
const closing = ref(false);
const busy = computed(() => saving.value || closing.value);
const configError = ref("");
const formOptions = computed<Options>(() => ({ form: { labelPosition: "top", size: "small", disabled: !canManage || busy.value }, submitBtn: false, resetBtn: false }));
const builtinConfig = computed(() => plugin.type === "tool" && hasBuiltinToolConfigComponent(plugin.name));
const customConfig = computed(() => builtinConfig.value || (plugin.type === "tool" && !!plugin.configComponent));
const configView = shallowRef<Component>();
const configInstance = shallowRef<ConfigComponentExpose>();
const ready = computed(() => (customConfig.value ? !!configView.value : !!formApi.value));
const boundCallAction = ref<(action: string, input?: Record<string, unknown>) => Promise<unknown>>(() => Promise.reject(new Error("无法管理工具")));

watch(() => plugin, async (_, __, onCleanup) => {
  let cancelled = false;
  onCleanup(() => { cancelled = true; });
  const targetName = plugin.name;
  const targetKey = `${plugin.type}:${targetName}`;
  boundCallAction.value = (action: string, input?: Record<string, unknown>) => {
    if (!canManage || plugin.installed === false) return Promise.reject(new Error("无法管理工具"));
    return enqueuePluginTask(targetKey, async () => {
      try {
        const { data } = await axios.post("/api/tools/action", { name: targetName, action, input }, { headers: { "x-coda-workspace": "1" } });
        if (data.code !== 200) throw new Error(data.message || "工具管理操作失败");
        return data.data;
      } catch (error) {
        if (axios.isAxiosError<{ message?: string }>(error)) {
          throw new Error(error.response?.data?.message || error.message || "工具管理操作失败");
        }
        throw error;
      }
    });
  };
  formApi.value = undefined;
  formCreateComponent.value = undefined;
  configView.value = undefined;
  configInstance.value = undefined;
  formRules.value = [];
  formValues.value = structuredClone(toRaw(plugin.config ?? {}));
  configError.value = "";
  loading.value = false;
  if (plugin.installed === false) return;
  loading.value = true;
  try {
    if (customConfig.value) {
      const [component, latest] = await Promise.all([
        builtinConfig.value
          ? loadBuiltinToolConfigComponent(plugin.name)
          : import("@coda/tools-scaffold/client").then(({ loadToolConfigComponent }) => loadToolConfigComponent(plugin.name)),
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
      return;
    }
    const formCreate = await loadFormCreate();
    if (cancelled) return;
    formRules.value = formCreate.copyRules(plugin.configRules ?? []);
    formCreateComponent.value = markRaw(formCreate);
  } catch (error) {
    if (!cancelled) configError.value = error instanceof Error ? error.message : customConfig.value ? "工具配置界面加载失败" : "配置表单加载失败";
  } finally {
    if (!cancelled) loading.value = false;
  }
}, { immediate: true });

/** 关闭前让自定义配置界面收尾（如停止进行中的下载）；失败时抛出并保留界面。 */
async function prepareClose() {
  if (busy.value) throw new Error("正在保存，请稍候");
  closing.value = true;
  configError.value = "";
  try {
    await configInstance.value?.prepareClose?.();
  } catch (error) {
    configError.value = axios.isAxiosError(error)
      ? error.response?.data?.message || "关闭配置失败，请重试"
      : error instanceof Error ? error.message : "关闭配置失败，请重试";
    throw error;
  } finally {
    closing.value = false;
  }
}

async function save() {
  if (!canManage || plugin.installed === false || busy.value || !ready.value) return;
  saving.value = true;
  configError.value = "";
  const targetPlugin = plugin;
  const targetKey = `${targetPlugin.type}:${targetPlugin.name}`;
  try {
    if (!customConfig.value && !(await formApi.value!.validate().catch(() => false))) return;
    await configInstance.value?.prepareClose?.();
    const values = customConfig.value ? formValues.value : formApi.value!.formData();
    const path = targetPlugin.type === "ext" ? "ext" : targetPlugin.type === "node" ? "nodes" : "tools";
    const { data } = await enqueuePluginTask(targetKey, () =>
      axios.put(`/api/${path}/save`, { name: targetPlugin.name, config: values }, { headers: { "x-coda-workspace": "1" } }),
    );
    if (data.code !== 200) throw new Error(data.message || "保存插件配置失败");
    targetPlugin.config = data.data;
    // 文件扩展的配置由工作台缓存，已打开的文档随事件更新。
    if (targetPlugin.type === "ext") window.dispatchEvent(new CustomEvent("coda:ext-config-updated", { detail: { name: targetPlugin.name, config: data.data } }));
    if (targetPlugin.type === "node") window.dispatchEvent(new Event("coda:node-config-updated"));
    toast.success("插件配置已保存");
    emit("saved");
  } catch (error) {
    configError.value = axios.isAxiosError(error)
      ? error.response?.data?.message || "保存失败，请重试；当前填写的内容已保留"
      : error instanceof Error ? error.message : "保存失败，请重试";
  } finally { saving.value = false; }
}

defineExpose({ save, prepareClose, ready, saving, busy });
</script>

<style lang="scss" scoped>
.pluginConfigForm {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-width: 0;

  .loadingHint {
    padding: var(--uiSpace12) 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
  }
}
</style>
