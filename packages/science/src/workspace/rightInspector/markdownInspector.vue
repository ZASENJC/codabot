<template>
  <section class="markdownInspector" :aria-busy="loading">
    <div v-if="!item" class="emptyInspector">
      <icon-notes :size="36" class="emptyIcon" aria-hidden="true" />
      <p class="emptyTitle">未选择知识卡或文稿</p>
      <p class="emptyDesc">在左栏选择「知识卡片」或「文稿」，即可预览公式、查看圆桌与文献溯源，或轻量编辑保存。</p>
    </div>

    <div v-else-if="loadError" class="errorState" role="alert">
      <icon-alert-circle :size="16" aria-hidden="true" />
      <span>{{ loadError }}</span>
      <actionButton variant="secondary" size="compact" compactTouch @click="loadFile">重试</actionButton>
    </div>

    <template v-else>
      <header class="docHeader">
        <div class="docTopRow">
          <div class="docTitleBox" :title="item.path">
            <h3 class="docTitle">{{ parsed.frontmatter?.title || item.title || item.slug }}</h3>
          </div>

          <div class="docActions">
            <button
              v-if="item.kind === 'knowledge'"
              type="button"
              class="pinBtn"
              :class="{ pinned: isPinned }"
              :aria-pressed="isPinned"
              @click="emit('togglePin', { kind: 'knowledge', id: item.path, path: item.path, title: parsed.frontmatter?.title || item.title || item.slug })">
              <icon-pin :size="13" aria-hidden="true" />
              <span>{{ isPinned ? "已固定" : "固定" }}</span>
            </button>

            <button
              type="button"
              class="pinBtn"
              title="以此文稿为底本启动标红标黄审校或三审三校"
              @click="emit('openOcrWorkflow', item.path)">
              <icon-scan :size="13" aria-hidden="true" />
              <span>三审三校</span>
            </button>

            <div class="docModeSwitch" role="tablist" aria-label="视图模式">
              <button type="button" class="modeBtn" role="tab" :aria-selected="!editing" @click="editing = false">预览</button>
              <button type="button" class="modeBtn" role="tab" :aria-selected="editing" @click="editing = true">编辑</button>
            </div>

            <actionButton
              variant="ink"
              size="compact"
              compactTouch
              :loading="saving"
              :disabled="!dirty || saving"
              @click="saveFile">
              <icon-device-floppy v-if="!saving" :size="13" aria-hidden="true" />
              <span>{{ dirty ? "保存" : "已保存" }}</span>
            </actionButton>
          </div>
        </div>

        <!-- YAML Frontmatter 溯源徽章栏 -->
        <div v-if="hasProvenance" class="provenanceBar" aria-label="来源溯源信息">
          <span v-if="createdAtText" class="provTag tabularNums">
            <icon-clock :size="12" aria-hidden="true" />
            <span>{{ createdAtText }}</span>
          </span>
          <span v-if="voteSummaryText" class="provTag info">
            <icon-gavel :size="12" aria-hidden="true" />
            <span>{{ voteSummaryText }}</span>
          </span>
          <span
            v-for="seat in seatBadges"
            :key="`${seat.roleName}:${seat.modelId}`"
            class="provTag">
            {{ seat.roleName }} · {{ seat.modelId }}
          </span>
          <button
            v-for="paperSlug in citedPapers"
            :key="paperSlug"
            type="button"
            class="citedPaperChip"
            :title="`点击在文献对照中打开 ${paperSlug}`"
            @click="emit('openPaper', paperSlug)">
            <icon-book :size="12" aria-hidden="true" />
            <span>{{ paperSlug }}</span>
          </button>
        </div>
      </header>

      <div class="docBody">
        <div
          v-if="!editing"
          class="previewScroll"
          :data-quote-kind="item.kind"
          :data-quote-title="parsed.frontmatter?.title || item.title || item.slug"
          :data-quote-path="item.path">
          <messageMarkdown :content="parsed.body || content" :directory="directory" />
        </div>
        <textarea
          v-else
          v-model="content"
          class="markdownEditor"
          spellcheck="false"
          aria-label="编辑 Markdown 原文"
          @keydown.meta.s.prevent="saveFile"
          @keydown.ctrl.s.prevent="saveFile" />
      </div>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { IconAlertCircle, IconBook, IconClock, IconDeviceFloppy, IconGavel, IconNotes, IconPin, IconScan } from "@tabler/icons-vue";
import { isAbortError, scienceApi, scienceErrorMessage, type PinnedReference, type ScienceMarkdownItem } from "../../api";
import { formatScienceTime, parseMarkdownFrontmatter } from "../../format";
import { useScienceHost } from "../../host";

const {
  toast,
  components: { actionButton, messageMarkdown },
} = useScienceHost();

const props = defineProps<{
  directory: string;
  item: ScienceMarkdownItem | null;
  pinnedRefs: readonly PinnedReference[];
}>();

const emit = defineEmits<{
  togglePin: [refItem: PinnedReference];
  openPaper: [slug: string];
  openOcrWorkflow: [path: string];
  saved: [];
}>();

const loading = ref(false);
const saving = ref(false);
const loadError = ref("");
const editing = ref(false);
const content = ref("");
const savedContent = ref("");
const revision = ref<string | undefined>();
let controller: AbortController | undefined;

const dirty = computed(() => content.value !== savedContent.value);
const parsed = computed(() => parseMarkdownFrontmatter(content.value));

const isPinned = computed(() =>
  Boolean(props.item && props.pinnedRefs.some(refItem => refItem.kind === "knowledge" && refItem.id === props.item!.path)),
);

const createdAtText = computed(() => {
  const raw = parsed.value.frontmatter?.createdAt ?? props.item?.createdAt;
  return raw ? formatScienceTime(raw) : "";
});

const voteSummaryText = computed(() => parsed.value.frontmatter?.voteSummary ?? props.item?.voteSummary ?? "");
const seatBadges = computed(() => parsed.value.frontmatter?.seats ?? props.item?.seats ?? []);
const citedPapers = computed(() => {
  const fromYaml = parsed.value.frontmatter?.citedPapers ?? [];
  const fromItem = props.item?.citedPapers ?? [];
  return [...new Set([...fromYaml, ...fromItem])];
});

const hasProvenance = computed(() =>
  Boolean(createdAtText.value || voteSummaryText.value || seatBadges.value.length || citedPapers.value.length),
);

watch(
  () => [props.directory, props.item?.path] as const,
  ([, path]) => {
    editing.value = false;
    if (path) void loadFile();
    else {
      content.value = "";
      savedContent.value = "";
      revision.value = undefined;
    }
  },
  { immediate: true },
);

onBeforeUnmount(() => controller?.abort());

async function loadFile() {
  if (!props.item) return;
  if (props.directory.startsWith("guidePreview://")) {
    const previewMd = [
      "# 表 2 消融实验三席位共识结论卡",
      "",
      "> 来源：三席位异构多模型圆桌 · 匿名互评投票 3 / 3 赞成",
      "",
      "## 核心发现",
      "- 在 48 篇 Zotero 精读文献与跨模态对齐基准对照下，异步批处理使检索校准误差下降 18.4%（$p < 0.01$）。",
      "- 已关联科研绘图脚本与 SHA-256 指纹留痕，确保实验图表与论文正文完全溯源一致。",
    ].join("\n");
    content.value = previewMd;
    savedContent.value = previewMd;
    revision.value = "3";
    loading.value = false;
    loadError.value = "";
    return;
  }
  controller?.abort();
  controller = new AbortController();
  loading.value = true;
  loadError.value = "";
  try {
    const res = await scienceApi.readKnowledge(props.directory, props.item.path, controller.signal);
    content.value = res.content;
    savedContent.value = res.content;
    revision.value = res.revision;
  } catch (error) {
    if (isAbortError(error)) return;
    loadError.value = scienceErrorMessage(error, "读取 Markdown 文件失败");
  } finally {
    loading.value = false;
  }
}

async function saveFile() {
  if (!props.item || !dirty.value || saving.value) return;
  saving.value = true;
  try {
    const res = await scienceApi.saveKnowledge({
      directory: props.directory,
      path: props.item.path,
      content: content.value,
      expectedRevision: revision.value,
    });
    savedContent.value = content.value;
    revision.value = res.revision;
    toast.success("已保存至本地工作区");
    emit("saved");
  } catch (error) {
    toast.error(scienceErrorMessage(error, "保存 Markdown 文件失败"));
  } finally {
    saving.value = false;
  }
}

defineExpose({
  isDirty: () => dirty.value,
  flushSave: () => (dirty.value ? saveFile() : Promise.resolve()),
});
</script>

<style scoped lang="scss">
.markdownInspector {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;

  .emptyInspector {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    flex: 1;
    padding: var(--uiSpace32) var(--uiSpace20);
    text-align: center;

    .emptyIcon { color: var(--uiTextTertiary); margin-bottom: var(--uiSpace12); }
    .emptyTitle { margin: 0 0 var(--uiSpace6); font-size: var(--uiFontTitleSm); font-weight: 600; }
    .emptyDesc { margin: 0; max-width: 340px; color: var(--uiTextTertiary); font-size: var(--uiFontBodySm); line-height: var(--uiLineBodySm); }
  }

  .errorState {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    margin: var(--uiSpace16);
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontBodySm);
  }

  .docHeader {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    flex-shrink: 0;
    padding: var(--uiSpace12) var(--uiSpace16);

    .docTopRow {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8);

      .docTitleBox {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace2);
        min-width: 0;

        .docTitle {
          margin: 0;
          font-family: var(--uiFontSerif);
          font-size: var(--uiFontTitle);
          line-height: var(--uiLineTitle);
          font-weight: 600;
          letter-spacing: -0.012em;
          text-wrap: balance;
        }

        .docPath {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          font-family: var(--uiFontMono);
          font-variant-numeric: tabular-nums slashed-zero;
        }
      }

      .docActions {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);

        .pinBtn {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          height: 26px;
          padding: 0 var(--uiSpace8);
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillDefault);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          cursor: pointer;

          &:hover { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
          &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
          &.pinned { background: var(--uiBrandTint); color: var(--uiBrandText); }
        }

        .docModeSwitch {
          display: inline-flex;
          gap: var(--uiSpace2);
          padding: var(--uiSpace2);
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillDefault);

          .modeBtn {
            height: 24px;
            padding: 0 var(--uiSpace12);
            border: 0;
            border-radius: var(--uiRadiusFull);
            background: transparent;
            color: var(--uiTextSecondary);
            font-size: var(--uiFontCaption);
            font-weight: 500;
            cursor: pointer;

            &:hover { color: var(--uiTextPrimary); }
            &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
            &[aria-selected="true"] {
              background: var(--uiBgElevated);
              box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
              color: var(--uiTextPrimary);
            }
          }
        }
      }
    }

    .provenanceBar {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace6);

      .provTag {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        padding: var(--uiSpace2) var(--uiSpace8);
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillSubtle);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);

        &.info {
          background: var(--uiInfoTint);
          color: var(--uiInfoText);
        }
      }

      .tabularNums { font-variant-numeric: tabular-nums; }

      .citedPaperChip {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        height: 22px;
        padding: 0 var(--uiSpace8);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
        font-size: var(--uiFontCaption);
        cursor: pointer;

        &:hover { background: var(--uiBrandTintStrong); }
        &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
      }
    }
  }

  .docBody {
    display: flex;
    flex: 1;
    min-height: 0;
    overflow: hidden;
    border-top: 1px solid var(--uiBorderSubtle);

    .previewScroll {
      flex: 1;
      overflow-y: auto;
      padding: var(--uiSpace16);
      font-size: var(--uiFontProse);
      line-height: var(--uiLineProse);
      text-wrap: pretty;
      text-autospace: normal;

      :deep(h1),
      :deep(h2) {
        font-family: var(--uiFontSerif);
        font-weight: 600;
        letter-spacing: -0.012em;
        margin: var(--uiSpace16) 0 var(--uiSpace8);
      }

      :deep(h1) { font-size: var(--uiFontHeading); line-height: var(--uiLineHeading); }
      :deep(h2) { font-size: var(--uiFontTitle); line-height: var(--uiLineTitle); }

      :deep(h3),
      :deep(h4) {
        font-size: var(--uiFontTitleSm);
        line-height: var(--uiLineTitleSm);
        font-weight: 600;
        margin: var(--uiSpace12) 0 var(--uiSpace6);
      }

      :deep(blockquote) {
        font-family: var(--uiFontSerif);
        color: var(--uiTextSecondary);
      }

      :deep(table) {
        width: 100%;
        border-collapse: collapse;
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
      }
    }

    .markdownEditor {
      flex: 1;
      width: 100%;
      height: 100%;
      padding: var(--uiSpace16);
      border: 0;
      outline: none;
      resize: none;
      background: transparent;
      color: var(--uiTextPrimary);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontMonoSize);
      line-height: var(--uiLineMono);
      caret-color: var(--uiBrand);
    }
  }
}
</style>
