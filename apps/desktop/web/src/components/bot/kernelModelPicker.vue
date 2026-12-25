<template>
  <div class="modelPopover compact" :class="{ expanded: open }" :title="tooltip">
    <div class="modelSelectHost">
      <selectBox
        ref="picker"
        class="modelSelectInput"
        :modelValue="model"
        :disabled="locked"
        :loading="loading"
        :ariaLabel="'选择 ' + kernelLabels[kernel] + ' 原生模型，当前为' + modelName"
        filterable
        :filterMethod="filter"
        defaultFirstOption
        fitInputWidth
        noMatchText="没有匹配的模型"
        placement="top-start"
        popperClass="codaModelSelectPopper"
        @visibleChange="toggle"
        @update:modelValue="pick">
        <template #prefix>
          <icon-search v-if="open" :size="16" aria-hidden="true" />
          <modelIcon v-else-if="displayModel" :model="displayModel.name" :size="16" />
          <icon-cpu v-else :size="16" aria-hidden="true" />
        </template>
        <template #label>
          <span class="modelSelectLabel">
            <span v-if="open">搜索模型…</span>
            <span v-else class="modelLabelMain">
              <span class="modelLabelViewport">{{ modelName }}</span>
            </span>
          </span>
        </template>
        <div v-if="loading" class="catalogNotice" role="status">正在读取 {{ kernelLabels[kernel] }} 模型…</div>
        <div v-else-if="error" class="catalogNotice" role="alert">{{ error }}</div>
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
import { computed, nextTick, ref } from "vue";
import { IconCpu, IconPhoto, IconSearch, IconWaveSine } from "@tabler/icons-vue";
import { modelIcon } from "@coda/model-icons";
import selectBox, { type SelectValue } from "@/components/ui/selectBox.vue";
import selectGroup from "@/components/ui/selectGroup.vue";
import selectOption from "@/components/ui/selectOption.vue";
import { effectiveModelForSelection, kernelLabels, type NativeSelection } from "./kernelMenu";

const props = defineProps<{
  kernel: "agy" | "codex";
  selection: NativeSelection;
  loading: boolean;
  error: string;
  active: boolean;
  disabled: boolean;
}>();
const emit = defineEmits<{
  openMenu: [];
  closeMenu: [];
  pickModel: [value: string];
}>();

const picker = ref<InstanceType<typeof selectBox>>();
const locked = computed(() => props.disabled || !props.active);
const open = ref(false);
const catalog = computed(() => props.selection.catalog);
const model = computed(() => props.selection.model ?? "");
const selected = computed(() => catalog.value?.models.find(item => item.key === model.value));
const displayModel = computed(() => {
  if (selected.value) return selected.value;
  const fallbackKey = effectiveModelForSelection(props.selection);
  return fallbackKey ? catalog.value?.models.find(item => item.key === fallbackKey) : undefined;
});
const modelName = computed(() => {
  if (!model.value) return "沿用内核当前模型";
  if (model.value === "ask") return "发送前选择";
  return selected.value?.name ?? "模型已不可用，请重选";
});
const tooltip = computed(() =>
  !model.value && displayModel.value ? `${modelName.value}（${displayModel.value.name}）` : modelName.value,
);
// 只搜用户可见名称，避免单个字母或数字误匹配宿主的选项摘要。
const search = ref("");
function filter(query: string) { search.value = query.trim().toLowerCase(); }
function matches(name: string) { return name.toLowerCase().includes(search.value); }
const visibleModels = computed(() => catalog.value?.models.filter(item => matches(item.name)));

async function toggle(visible: boolean) {
  open.value = visible;
  if (!visible) {
    search.value = "";
    emit("closeMenu");
    await nextTick();
    if (!open.value) picker.value?.blur();
    return;
  }
  if (!locked.value) emit("openMenu");
}

function pick(value: SelectValue) {
  if (locked.value || typeof value !== "string") return;
  emit("pickModel", value);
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
