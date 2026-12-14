<template>
  <div class="modelPopover compact" :class="{ expanded: open }" :title="label">
    <div class="modelSelectHost">
      <selectBox
        ref="picker"
        class="modelSelectInput"
        :modelValue="model"
        :disabled="locked"
        :loading="loading"
        :ariaLabel="'选择 ' + kernelLabels[kernel] + ' 原生模型与推理强度，当前为' + label"
        filterable
        :filterMethod="filter"
        defaultFirstOption
        fitInputWidth
        noMatchText="没有匹配的模型或档位"
        placement="top-start"
        popperClass="codaModelSelectPopper"
        @visibleChange="toggle"
        @update:modelValue="pick">
        <template #prefix>
          <icon-search v-if="open" :size="16" aria-hidden="true" />
          <modelIcon v-else-if="selected" :model="selected.name" :size="16" />
          <icon-cpu v-else :size="16" aria-hidden="true" />
        </template>
        <template #label>
          <span class="modelSelectLabel">
            <span v-if="open">搜索模型…</span>
            <span v-else class="modelLabelMain">
              <span class="modelLabelViewport">{{ modelName }}</span>
              <span v-if="effortName" class="modelEffortBadge">{{ effortName }}</span>
            </span>
          </span>
        </template>
        <div v-if="loading" class="catalogNotice" role="status">正在读取 {{ kernelLabels[kernel] }} 模型…</div>
        <div v-else-if="error" class="catalogNotice" role="alert">{{ error }}</div>
        <selectGroup v-if="levels.length" :label="'推理强度 · ' + modelName">
          <selectOption v-for="level in visibleLevels" :key="level.key" :value="'effort:' + level.key" :label="level.name">
            <span class="modelOptionRow">
              <icon-adjustments-horizontal :size="16" aria-hidden="true" />
              <span class="modelOptionName">{{ level.name }}</span>
              <icon-check v-if="level.key === selection.effort" :size="16" role="img" aria-label="已选" />
            </span>
          </selectOption>
        </selectGroup>
        <selectGroup :label="kernelLabels[kernel] + ' 原生模型'">
          <selectOption v-for="item in visibleModels" :key="item.key" :value="item.key" :label="item.name">
            <span class="modelOptionRow" :title="item.name">
              <modelIcon :model="item.name" :size="16" />
              <span class="modelOptionName">{{ item.name }}</span>
              <icon-photo v-if="item.image" :size="15" role="img" aria-label="支持图片" />
              <icon-wave-sine v-if="item.audio" :size="16" role="img" aria-label="支持音频" />
            </span>
          </selectOption>
        </selectGroup>
        <selectGroup label="选择方式">
          <selectOption v-if="matches('沿用内核当前模型')" value="" label="沿用内核当前模型" />
          <selectOption v-if="matches('发送前选择')" value="ask" label="发送前选择" />
        </selectGroup>
      </selectBox>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { IconAdjustmentsHorizontal, IconCheck, IconCpu, IconPhoto, IconSearch, IconWaveSine } from "@tabler/icons-vue";
import type { ClientKernelCatalog } from "@coda/contracts/clientPolicy";
import { modelIcon } from "@coda/model-icons";
import selectBox, { type SelectValue } from "@/components/ui/selectBox.vue";
import selectGroup from "@/components/ui/selectGroup.vue";
import selectOption from "@/components/ui/selectOption.vue";
import { kernelLabels, readKernelCatalog, type NativeSelection } from "./kernelMenu";

const props = defineProps<{ kernel: "agy" | "codex"; file: string; active: boolean; disabled: boolean }>();
const selection = defineModel<NativeSelection>({ required: true });
const picker = ref<InstanceType<typeof selectBox>>();
const locked = computed(() => props.disabled || !props.active);
const open = ref(false);
const loading = ref(false);
const error = ref("");
const catalog = computed(() => selection.value.catalog);
const model = computed(() => selection.value.model ?? "");
const selected = computed(() => catalog.value?.models.find(item => item.key === model.value));
const modelName = computed(() => {
  if (!model.value) return "沿用内核当前模型";
  if (model.value === "ask") return "发送前选择";
  return selected.value?.name ?? "模型已不可用，请重选";
});
function levelsFor(menu: ClientKernelCatalog | undefined, key: string) {
  if (!menu || !key || key === "ask") return [];
  return key === menu.model ? menu.efforts : menu.models.find(item => item.key === key)?.levels ?? [];
}
const levels = computed(() => levelsFor(catalog.value, model.value));
const effortName = computed(() => levels.value.find(item => item.key === selection.value.effort)?.name);
const label = computed(() => [modelName.value, effortName.value].filter(Boolean).join(" · "));
// 只搜用户可见名称，避免单个字母或数字误匹配宿主的选项摘要。
const search = ref("");
function filter(query: string) { search.value = query.trim().toLowerCase(); }
function matches(name: string) { return name.toLowerCase().includes(search.value); }
const visibleLevels = computed(() => levels.value.filter(item => matches(item.name)));
const visibleModels = computed(() => catalog.value?.models.filter(item => matches(item.name)));
let request: AbortController | undefined;

function cancel() {
  request?.abort();
  request = undefined;
  loading.value = false;
}
onBeforeUnmount(cancel);
watch(locked, disabled => { if (disabled) cancel(); });

async function toggle(visible: boolean) {
  open.value = visible;
  cancel();
  if (!visible) {
    await nextTick();
    if (!open.value) picker.value?.blur();
    return;
  }
  if (locked.value) return;
  const previous = selection.value;
  const kernelModel = model.value && model.value !== "ask" ? model.value : undefined;
  const needLevels = props.kernel === "agy" && kernelModel && kernelModel !== catalog.value?.model;
  if (!needLevels && catalog.value?.models.length && Date.now() - (previous.loaded ?? 0) < 30000) return;
  const current = new AbortController();
  request = current;
  error.value = "";
  loading.value = true;
  try {
    const result = await readKernelCatalog(
      { sessionFile: props.file, localKernel: props.kernel, kernelModel },
      AbortSignal.any([current.signal, AbortSignal.timeout(23000)]),
    );
    if (!current.signal.aborted && !locked.value && previous === selection.value) {
      const effort = levelsFor(result, model.value).find(level => level.key === previous.effort)?.key;
      selection.value = { ...previous, catalog: result, effort, loaded: Date.now() };
    }
  } catch (err) {
    if (!current.signal.aborted) error.value = err instanceof Error ? err.message : "无法读取原生模型";
  } finally {
    if (request === current) loading.value = false;
  }
}

function pick(value: SelectValue) {
  if (locked.value || typeof value !== "string") return;
  if (value.startsWith("effort:")) {
    const effort = levels.value.find(item => "effort:" + item.key === value);
    if (effort && selected.value) selection.value = { ...selection.value, effort: effort.key };
  } else if (value !== model.value) {
    selection.value = {
      ...selection.value,
      model: value || undefined,
      effort: value === catalog.value?.model ? catalog.value.effort : undefined,
    };
  }
}
</script>

<style scoped lang="scss">
.catalogNotice {
  padding: var(--uiSpace8) var(--uiMenuItemPaddingX);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  overflow-wrap: anywhere;
}
</style>
