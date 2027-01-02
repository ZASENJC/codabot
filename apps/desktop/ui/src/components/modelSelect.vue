<template>
  <selectBox
    :id="id"
    class="modelSelect"
    :modelValue="chosen?.modelId ?? modelId"
    filterable
    defaultFirstOption
    :filterMethod="search"
    :size="size"
    :loading="loading"
    :disabled="disabled"
    :placeholder="open ? '搜索模型…' : placeholder"
    :placement="placement"
    :ariaLabel="!open && chosen?.sourceId ? [ariaLabel, name.text].filter(Boolean).join('，') : ariaLabel"
    :noDataText="searching ? '没有匹配的模型' : '没有可用模型'"
    noMatchText="没有匹配的模型"
    popperClass="modelSelectPopper"
    @update:modelValue="modelId = String($event)"
    @visibleChange="onVisibleChange">
    <template v-if="sites.length" #toolbar>
      <modelSourceFilter v-model:site="site" v-model:account="account" :sites="sites" :accounts="accounts" />
    </template>
    <template v-if="open || modelId" #prefix>
      <icon-search v-if="open" :size="15" aria-hidden="true" />
      <modelIcon v-else :model="chosen?.upstreamModelId ?? chosen?.modelId ?? modelId" :size="15" />
    </template>
    <template #label>
      <span class="modelSelectText" :class="{ offline: offline && !open }" :title="open ? undefined : name.text">
        <span>{{ caption.text }}</span>
        <code v-if="caption.code" dir="ltr">{{ caption.code }}</code>
      </span>
    </template>
    <template v-if="searching">
      <selectOption v-for="entry in ranked" :key="entry.model.modelId" :value="entry.model.modelId" :label="entry.model.label">
        <modelRow :model="entry.model" :query="query" :hint="hintOf(entry.model, groups.length > 1 ? entry.groupLabel : '')" :note="noteFor(entry.model)" />
      </selectOption>
    </template>
    <template v-else>
      <selectOption v-if="emptyLabel" value="" :label="emptyLabel" />
      <selectOption v-if="offline" :value="modelId" :label="name.text" disabled>
        <modelRow :model="{ modelId, label: name.text }" :tag="offlineModelTag" />
      </selectOption>
      <selectGroup v-for="group in groups" :key="group.id" :label="groupCaption(group.label, group.models[0])">
        <selectOption v-for="model in group.models" :key="model.modelId" :value="model.modelId" :label="model.label">
          <modelRow :model="model" :hint="hintOf(model)" :note="noteFor(model)" />
        </selectOption>
      </selectGroup>
    </template>
  </selectBox>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { IconSearch } from "@tabler/icons-vue";
import { createModelNamer, groupCaption, groupModels, isModelOffline, offlineModelHint, offlineModelTag, type CatalogEntry } from "@coda/contracts/modelCatalog";
import { modelIcon } from "@coda/model-icons";
import selectBox from "@coda/ui/selectBox";
import selectGroup from "@coda/ui/selectGroup";
import selectOption from "@coda/ui/selectOption";
import type { FloatingPlacement } from "@coda/ui/floating";
import { filterAndRankModels, type SearchableModel } from "@/lib/modelSearch";
import { aiModelsReady, ensureAiModelsLoaded, modelChoices, modelSourceAway, modelUnread, supportsVision, type ResolvedAiModel } from "@/stores/settings";
import modelRow from "./modelRow.vue";
import modelSourceFilter from "./modelSourceFilter.vue";
import { selectedCaption, useModelSources } from "@/lib/modelSources";

type ModelItem = CatalogEntry & SearchableModel & Pick<ResolvedAiModel, "pricing">;

// 表单里选一个模型：按分组列出名称与倍率，选中后重名的带上分组，已下线的照旧列着并提示重选。各模块的设置与配置共用。
// 对话输入框用 `modelPopover.vue`（另带思考强度与上下文），外部内核用 `kernels/kernelModelList.vue`。
const modelId = defineModel<string>({ default: "" });
const props = withDefaults(defineProps<{
  /** 可选的模型，默认取账号与自定义供应商的目录。 */
  models?: readonly ModelItem[];
  /** `models` 读完整了没有。没读完时不说所选模型已下线。 */
  ready?: boolean;
  /** 允许不选时，空值那一项怎么写。 */
  emptyLabel?: string;
  /** 用来看图：能看图的排在各组前面并标明。只对默认目录有效。 */
  vision?: boolean;
  /** 某个模型要特别说明的，写在它那一行。 */
  noteOf?: (model: ModelItem) => string;
  id?: string;
  placeholder?: string;
  ariaLabel?: string;
  size?: "small" | "medium" | "large" | "default";
  placement?: FloatingPlacement;
  loading?: boolean;
  disabled?: boolean;
}>(), {
  models: undefined,
  ready: undefined,
  emptyLabel: undefined,
  noteOf: undefined,
  id: undefined,
  placeholder: "选择模型",
  ariaLabel: "选择模型",
  size: "default",
  placement: "bottom-start",
});
const emit = defineEmits<{ visibleChange: [visible: boolean] }>();

const open = ref(false);
const query = ref("");
const searching = computed(() => Boolean(query.value.trim()));
const search = (value: string) => { query.value = value; };

const list = computed<readonly ModelItem[]>(() => props.models ?? modelChoices.value);
const { site, account, sites, accounts, filtered } = useModelSources(list, open);
const seesImages = (model: ModelItem) => props.vision && supportsVision(model as ResolvedAiModel);
const groups = computed(() => {
  const all = groupModels(filtered.value);
  if (!props.vision) return all;
  return all.map(group => ({ ...group, models: [...group.models].sort((left, right) => Number(seesImages(right)) - Number(seesImages(left))) }));
});
const ranked = computed(() => filterAndRankModels(groups.value, query.value));

const nameOf = computed(() => createModelNamer(list.value));
const name = computed(() => nameOf.value(modelId.value));
const chosen = computed(() => name.value.model);
const offline = computed(() => (props.models ? props.ready ?? props.models.length > 0 : aiModelsReady.value)
  && !modelUnread(modelId.value) && !modelSourceAway(modelId.value) && isModelOffline(modelId.value, list.value));
const labelText = computed(() => {
  if (open.value) return "搜索模型…";
  if (!modelId.value) return props.emptyLabel ?? props.placeholder;
  return offline.value ? offlineModelHint : name.value.text;
});
const caption = computed(() => selectedCaption(labelText.value, open.value || offline.value ? undefined : chosen.value));
const hintOf = (model: ModelItem, group = "") => [groupCaption(group, model), nameOf.value(model.modelId).id].filter(Boolean).join(" · ");
const noteFor = (model: ModelItem) => [seesImages(model) && "视觉", props.noteOf?.(model)].filter(Boolean).join(" · ");

function onVisibleChange(visible: boolean) {
  open.value = visible;
  query.value = "";
  if (visible && !props.models) ensureAiModelsLoaded();
  emit("visibleChange", visible);
}
</script>

<style lang="scss">
// 弹层挂在 body 上。名称长时在行内截断，不把弹层撑宽；选择框自己写了行内宽度，要盖过它。
.modelSelectPopper {
  &:has(.modelSourceFilter) {
    min-width: min(320px, calc(100vw - 24px)) !important;
    max-width: min(320px, calc(100vw - 24px)) !important;
  }
  max-width: min(360px, calc(100vw - 24px)) !important;
}
</style>

<style scoped lang="scss">
.modelSelectText {
  display: flex;
  gap: var(--uiSpace6);
  align-items: center;
  min-width: 0;
  white-space: nowrap;

  > span {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  code {
    flex: none;
    max-width: 45%;
    overflow: hidden;
    text-overflow: ellipsis;
    font: var(--uiFontLabel)/var(--uiLineLabel) var(--uiFontMono);
    color: var(--uiTextSecondary);
  }

  &.offline {
    color: var(--uiWarningText);
  }
}
</style>
