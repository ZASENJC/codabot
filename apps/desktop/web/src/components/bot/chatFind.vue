<template>
  <section class="chatFind" role="search" aria-label="查找当前对话" @keydown="onKeydown">
    <div class="findControls">
      <textInput ref="field" v-model="query" class="findText" aria-label="查找当前对话" placeholder="查找消息或附件" :maxlength="200" autocomplete="off" :spellcheck="false">
        <template #prefix><icon-search :size="16" /></template>
      </textInput>
      <selectBox v-model="source" class="findSource" ariaLabel="消息来源" @visibleChange="selecting = $event">
        <selectOption v-for="item in filters" :key="item.key" :label="item.label" :value="item.key" />
      </selectBox>
      <div class="findActions">
        <span class="resultCount" role="status" aria-live="polite">{{ !searching ? "" : results.length ? (position + 1) + " / " + results.length : "无结果" }}</span>
        <actionButton iconOnly aria-label="上一条匹配消息" title="上一条 · Shift + Enter" :disabled="results.length < 2" @click="move(-1)">
          <icon-chevron-up :size="16" aria-hidden="true" />
        </actionButton>
        <actionButton iconOnly aria-label="下一条匹配消息" title="下一条 · Enter" :disabled="results.length < 2" @click="move(1)">
          <icon-chevron-down :size="16" aria-hidden="true" />
        </actionButton>
        <actionButton iconOnly aria-label="关闭查找" title="关闭查找 · Esc" @click="close"><icon-x :size="16" aria-hidden="true" /></actionButton>
      </div>
    </div>
    <div v-if="preview" class="findPreview" aria-live="polite">
      <span>{{ preview.name }}</span>
      <button type="button" title="定位到这条消息" @click="locate">{{ preview.before }}<mark>{{ preview.hit }}</mark>{{ preview.after }}</button>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from "vue";
import { IconChevronDown, IconChevronUp, IconSearch, IconX } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import textInput from "@/components/ui/textInput.vue";
import type { AgentMessage } from "@/components/agent/types";
import { kernelLabels } from "./kernelMenu";

const props = defineProps<{ messages: AgentMessage[]; room: boolean }>();
const emit = defineEmits<{ select: [id: string]; close: [] }>();
const field = ref<InstanceType<typeof textInput>>();
const query = ref("");
const source = ref("all");
const selecting = ref(false);
const selected = ref("");
const filters = computed(() => [
  { key: "all", label: "全部消息" }, { key: "user", label: "我的消息" },
  ...(props.room ? [{ key: "member", label: "群成员" }] : Object.entries(kernelLabels).map(([key, label]) => ({ key, label }))),
]);
const needle = computed(() => query.value.trim().toLocaleLowerCase());
const searching = computed(() => Boolean(needle.value) || source.value !== "all");
// 仅索引当前列表可见正文和附件显示名。关闭、换角色或换端就释放，不读文件、工具参数和思考过程。
const documents = computed(() => props.messages.flatMap(item => {
  const text = [item.content, ...(item.attachments?.map(file => file.name) ?? [])].filter(Boolean).join(" ").replace(/\s+/g, " ").trim();
  if (!text) return [];
  const key = item.role === "user" ? "user" : props.room ? "member" : item.kernel ?? "codacli";
  const name = key === "user" ? "我" : key === "member" ? item.memberSpeaker?.name || "群成员" : kernelLabels[key];
  return [{ id: props.room ? item.entryId ?? item.id : item.id, key, name, text, lower: text.toLocaleLowerCase() }];
}));
const results = computed(() => searching.value ? documents.value.filter(item =>
  (source.value === "all" || source.value === item.key) && item.lower.includes(needle.value)) : []);
const position = computed(() => results.value.findIndex(item => item.id === selected.value));
const preview = computed(() => {
  const item = results.value[position.value];
  if (!item) return;
  const index = item.lower.indexOf(needle.value);
  const start = Math.max(0, index - 12);
  return {
    name: item.name,
    before: (start > 0 ? "…" : "") + item.text.slice(start, index),
    hit: item.text.slice(index, index + needle.value.length),
    after: item.text.slice(index + needle.value.length, index + needle.value.length + 72),
  };
});

function locate() {
  emit("select", selected.value);
}
function choose(id: string) {
  selected.value = id;
  void nextTick(locate);
}
function move(direction: number) {
  const size = results.value.length;
  if (size) choose(results.value[(position.value + direction + size) % size].id);
}
function close() {
  emit("select", "");
  emit("close");
}
function onKeydown(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229 || event.defaultPrevented || selecting.value) return;
  if (event.key === "Escape") close();
  else if (event.key === "Enter" && event.target instanceof HTMLInputElement) move(event.shiftKey ? -1 : 1);
  else return;
  event.preventDefault();
  event.stopPropagation();
}
function focus() { field.value?.focus(); field.value?.select(); }
watch([needle, source], () => choose(results.value.at(-1)?.id ?? ""), { flush: "post" });
watch(results, rows => {
  if (!rows.some(item => item.id === selected.value)) choose(rows.at(-1)?.id ?? "");
});
defineExpose({ focus });
onMounted(focus);
</script>

<style scoped lang="scss">
.chatFind {
  flex: none;
  min-width: 0;
  padding: var(--uiSpace8) var(--uiSpace12);
  container: chatFind / inline-size;
  .findControls, .findActions, .findPreview {
    display: flex;
    align-items: center;
    gap: var(--uiSpace4);
  }
  .findControls {
    :deep(.findText) { flex: 1; min-width: 0; }
    :deep(.findSource) { width: 170px; flex: none; }
    .findActions {
      flex: none;
      .resultCount {
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
        font-variant-numeric: tabular-nums;
        white-space: nowrap;
        padding: 0 var(--uiSpace8);
      }
    }
  }
  .findPreview {
    margin-top: var(--uiSpace8);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    color: var(--uiTextSecondary);
    > span { flex: none; max-width: 32%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    button {
      min-width: 0;
      overflow: hidden;
      background: transparent;
      border: none;
      color: var(--uiTextPrimary);
      font: inherit;
      cursor: pointer;
      white-space: nowrap;
      text-overflow: ellipsis;
      border-radius: var(--uiRadiusSm);
      padding: var(--uiSpace2) var(--uiSpace8);
      &:hover, &:focus-visible { outline: none; background: var(--uiFillDefault); }
      mark { color: var(--uiAccent); background: transparent; font-weight: 600; }
    }
  }
  @container chatFind (max-width: 530px) {
    .findControls {
      flex-wrap: wrap;
      :deep(.findText) { flex-basis: 100%; }
      :deep(.findSource) { flex: 1; min-width: 0; }
      .findActions { margin-left: auto; }
    }
  }
}
</style>
