<template>
  <footer class="docQuestion" aria-label="向 Coda 提问">
    <div class="questionTools">
      <span class="scopeLabel" aria-live="polite">{{ sources.length ? `已引用 ${sources.length} 处` : "当前全文" }}</span>
      <actionButton
        variant="secondary"
        compactTouch
        :title="sources.length >= maxSources ? '最多引用 5 处，可先移除已有引用' : candidate.excerpt || candidate.label"
        :disabled="busy || alreadyAdded || sources.length >= maxSources"
        @pointerdown.prevent
        @click="addSource(candidate)">
        <icon-plus :size="14" aria-hidden="true" />
        <span class="clip">{{ alreadyAdded ? "已引用" : "引用" }}{{ selection ? "选段" : candidate.label }}</span>
      </actionButton>
      <actionButton v-if="candidate.label !== '全文'" compactTouch :disabled="busy || wholeAdded || sources.length >= maxSources"
        @click="addSource(whole)">引用全文</actionButton>
      <actionButton v-if="sources.length" compactTouch :disabled="busy" @click="emit('minimize')">
        继续选文档
      </actionButton>
      <div class="suggestions">
        <actionButton v-for="item in suggestions" :key="item.label" compactTouch
          :disabled="busy" :title="item.text" @click="suggest(item.text)">
          {{ item.label }}
        </actionButton>
      </div>
    </div>
    <div v-if="displayed.length" class="sourceList" aria-label="文档引用">
      <span v-if="!sources.length">上次提问</span>
      <div v-for="(source, index) in displayed" :key="index" class="source">
        <actionButton compactTouch :disabled="busy"
          :title="[source.file.absolutePath, source.label, source.excerpt].filter(Boolean).join(' · ')"
          :aria-label="`定位引用 ${index + 1}，${referenceName(source)}，${source.label}`"
          @click="emit('locate', source)">
          <span class="clip">[{{ index + 1 }}] {{ referenceName(source) }} · {{ source.label }} {{ source.excerpt }}</span>
        </actionButton>
        <actionButton iconOnly compactTouch :disabled="busy" :aria-label="`移除引用 ${index + 1}`"
          @click="displayed.splice(index, 1)">
          <icon-x :size="13" aria-hidden="true" />
        </actionButton>
      </div>
      <actionButton v-if="!sources.length" compactTouch :disabled="busy" @click="sources = [...recent]">沿用引用</actionButton>
    </div>
    <div v-if="proposalAvailable" class="revisionChoice">
      <actionButton compactTouch :disabled="busy" :variant="propose ? 'ink' : 'secondary'"
        :aria-pressed="propose" @click="toggleProposal">Word 修订</actionButton>
      <span>{{ propose ? "发送后将请求 Coda 写入修订，可在 Work 中逐条审阅。" : "默认只读，可切换为修订请求。" }}</span>
    </div>
    <div class="questionRow">
      <textInput ref="input" v-model="question" type="textarea" resize="none"
        :autosize="{ minRows: 1, maxRows: 4 }" :disabled="busy"
        aria-label="文档问题" placeholder="问 Coda，加入对话后再发送" @keydown="onKeydown" />
      <actionButton variant="ink" size="medium" :loading="busy" :disabled="!question.trim()" @click="apply">
        <icon-message-plus :size="16" aria-hidden="true" />
        {{ propose ? "加入修订请求" : "加入对话" }}
      </actionButton>
    </div>
    <p v-if="failure" role="alert">{{ failure }}</p>
  </footer>
</template>

<script setup lang="ts">
import { computed, ref, shallowRef, watch } from "vue";
import { IconMessagePlus, IconPlus, IconX } from "@tabler/icons-vue";
import type { ExcelCellDetail } from "@coda/doc-editors";
import actionButton from "@/components/ui/actionButton.vue";
import textInput from "@/components/ui/textInput.vue";
import type { ResolvedDialogFile } from "@/lib/codaFiles";
import { canPropose, cellReference, documentPrompt, referenceName, sameReference, selectionReference, type DocReference } from "./docQuestion";

const props = defineProps<{
  file: ResolvedDialogFile;
  appendDraft: (prompt: string) => Promise<boolean>;
}>();
const emit = defineEmits<{ applied: [propose: boolean]; locate: [source: DocReference]; minimize: [] }>();

const question = ref("");
const input = ref<InstanceType<typeof textInput>>();
const busy = ref(false);
const failure = ref("");
const maxSources = 5;
const sources = ref<DocReference[]>([]);
const recent = ref<DocReference[]>([]);
const displayed = computed(() => sources.value.length ? sources.value : recent.value);
const propose = ref(false);
const selection = shallowRef<ReturnType<typeof selectionReference>>();
const cell = shallowRef<ReturnType<typeof cellReference>>();
const page = ref(0);
const pdf = computed(() => /\.pdf$/i.test(props.file.path));
const canSelect = computed(() => pdf.value || /\.(docx?|docm|dotx|odt|rtf)$/i.test(props.file.path));
const whole = computed<DocReference>(() => ({ file: props.file, label: "全文" }));
const candidate = computed<DocReference>(() => {
  const location = selection.value || cell.value;
  if (location) return { file: props.file, ...location };
  if (!page.value) return whole.value;
  const label = pdf.value ? `第 ${page.value} 页` : `第 ${page.value} 张幻灯片`;
  return { file: props.file, label, page: page.value };
});
const alreadyAdded = computed(() => sources.value.some(item => sameReference(item, candidate.value)));
const wholeAdded = computed(() => sources.value.some(item => sameReference(item, whole.value)));

const proposalAvailable = computed(() => canPropose(sources.value) &&
  sources.value[0]?.file.absolutePath === props.file.absolutePath);

watch(() => props.file.absolutePath, resetLocation, { flush: "sync" });
watch(() => sources.value[0], () => { propose.value = false; });
watch(() => sources.value.length, () => { propose.value = false; });

function resetLocation() {
  selection.value = undefined;
  cell.value = undefined;
  page.value = 0;
  propose.value = false;
}

function toggleProposal() {
  propose.value = !propose.value;
  if (propose.value && !question.value.trim()) question.value = "请精简这段文字，保留原意、事实和数字。";
  input.value?.focus();
}

const suggestions = computed(() => [
  { label: "提炼要点", text: "请用三句话概括核心结论，并列出支持每条结论的关键证据。" },
  sources.value.length > 1
    ? { label: "对比引用", text: "请逐项对比这些引用，列出一致之处、差异和可能的矛盾。" }
    : cell.value
      ? { label: "核对数据", text: "请核对数据和公式，说明计算依据，标出异常值与需要复核的单元格。" }
      : page.value && !pdf.value
        ? { label: "准备讲稿", text: "请按幻灯片顺序写出简短自然的讲稿，并补上必要的过渡句。" }
        : { label: "通俗解释", text: "请用通俗的话解释主要观点、前提和局限，并举一个例子。" },
  { label: "提取待办", text: "请按事项、负责人、期限和出处整理待办，缺失信息标为未提及。" },
]);

function addSource(source: DocReference) {
  if (sources.value.some(item => sameReference(item, source)) || sources.value.length >= maxSources) return;
  sources.value.push(source);
  input.value?.focus();
}

function suggest(text: string) {
  const existing = question.value.trimEnd();
  if (!existing.endsWith(text)) question.value = existing ? existing + "\n" + text : text;
  input.value?.focus();
}

function onKeydown(event: KeyboardEvent) {
  if (event.key !== "Enter" || event.shiftKey || event.isComposing || event.keyCode === 229) return;
  event.preventDefault();
  if (!event.repeat) void apply();
}

async function apply() {
  if (busy.value || !question.value.trim()) return;
  busy.value = true;
  failure.value = "";
  try {
    const references = sources.value.length ? [...sources.value] : [whole.value];
    const file = props.file.absolutePath;
    const requestRevision = propose.value && proposalAvailable.value;
    if (await props.appendDraft(documentPrompt(references, question.value, requestRevision))) {
      recent.value = references;
      question.value = "";
      sources.value = [];
      if (props.file.absolutePath === file) emit("applied", requestRevision);
      return;
    }
  } catch {
    // 保留问题和已选引用，由用户决定何时重试。
  } finally {
    busy.value = false;
  }
  failure.value = "请先结束历史消息编辑或等待输入框可用，再加入对话。";
}

defineExpose({
  resetLocation,
  captureSelection(viewer: HTMLElement) {
    if (canSelect.value) selection.value = selectionReference(viewer);
  },
  setCell(detail: ExcelCellDetail | null, name: string) {
    cell.value = detail ? cellReference(detail, name) : undefined;
  },
  setPage(value: number) {
    page.value = value;
    selection.value = undefined;
  },
});
</script>

<style scoped lang="scss">
.docQuestion {
  flex: none;
  padding: var(--uiSpace8) var(--uiSpace16) var(--uiSpace12);
  background: var(--uiBgElevated);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);

  .questionTools, .questionRow, .sourceList, .suggestions {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
  }

  .questionTools, .sourceList {
    flex-wrap: wrap;
    margin-bottom: var(--uiSpace6);

    .actionButton { max-width: min(100%, 240px); }
    .clip {
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }
  }

  .sourceList {
    max-height: 100px;
    overflow-y: auto;
    .source {
      display: flex;
      align-items: center;
      max-width: 100%;
      background: var(--uiFillSubtle);
      border-radius: var(--uiRadiusFull);
      .actionButton:first-child { flex-shrink: 1; min-width: 0; }
    }
  }
  .revisionChoice {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    margin-bottom: var(--uiSpace6);
  }
  .scopeLabel { font-weight: 600; color: var(--uiTextPrimary); }
  .suggestions {
    margin-inline-start: auto;
    flex-wrap: wrap;
    gap: 0;
  }

  .questionRow {
    align-items: flex-end;
    > :first-child { flex: 1; min-width: 0; }
  }

  p { margin: var(--uiSpace6) 0 0; color: var(--uiDangerText); }
}
</style>
