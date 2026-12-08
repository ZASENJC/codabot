<template>
  <section class="figureInspector" :aria-busy="loading">
    <div v-if="!figId" class="emptyInspector">
      <icon-chart-line :size="36" class="emptyIcon" aria-hidden="true" />
      <p class="emptyTitle">未选择科研图表</p>
      <p class="emptyDesc">在左栏选择「科研图表」，可检视渲染图、源数据 SHA-256 哈希校验、环境指纹与只读源码 Diff（零 IDE 化）。</p>
    </div>

    <div v-else-if="loadError" class="errorState" role="alert">
      <icon-alert-circle :size="16" aria-hidden="true" />
      <span>{{ loadError }}</span>
      <actionButton variant="secondary" size="compact" compactTouch @click="loadDetail">重试</actionButton>
    </div>

    <template v-else-if="detail">
      <header class="figureHeader">
        <div class="headerTop">
          <div class="titleBlock">
            <h3 class="figureTitle">{{ detail.title || detail.figId }}</h3>
            <span class="figureIdTag">{{ detail.figId }}</span>
          </div>

          <div class="viewModeSwitch" role="tablist" aria-label="图表版本对比模式">
            <button type="button" class="modeBtn" role="tab" :aria-selected="!compareMode" @click="compareMode = false">
              单版检视
            </button>
            <button
              type="button"
              class="modeBtn"
              role="tab"
              :disabled="detail.versions.length < 2"
              :aria-selected="compareMode"
              @click="enableCompare">
              双版本对比
            </button>
          </div>
        </div>

        <!-- 版本时间轴胶囊 -->
        <div class="timelineRow" role="list" aria-label="图表版本时间轴">
          <button
            v-for="ver in detail.versions"
            :key="ver.version"
            type="button"
            class="versionPill"
            role="listitem"
            :class="{
              selected: selectedVersion === ver.version,
              activePointer: detail.currentVersion === ver.version,
            }"
            @click="selectVersion(ver.version)">
            <span class="tabularNums">{{ ver.version }}</span>
            <span v-if="detail.currentVersion === ver.version" class="activeBadge">当前激活</span>
          </button>
        </div>

        <!-- 双版本对比选择器 -->
        <transition name="sciPanelDown">
          <div v-if="compareMode && detail.versions.length >= 2" class="comparePickers">
            <div class="pickerItem">
              <span class="pickerLabel">基准版</span>
              <selectBox v-model="baseVersion" size="small" ariaLabel="选择基准版本" @change="loadDetail">
                <selectOption v-for="v in detail.versions" :key="v.version" :label="v.version" :value="v.version" />
              </selectBox>
            </div>
            <icon-arrow-right :size="14" class="compareArrow" aria-hidden="true" />
            <div class="pickerItem">
              <span class="pickerLabel">目标版</span>
              <selectBox v-model="selectedVersion" size="small" ariaLabel="选择目标版本" @change="loadDetail">
                <selectOption v-for="v in detail.versions" :key="v.version" :label="v.version" :value="v.version" />
              </selectBox>
            </div>
          </div>
        </transition>

        <!-- 源数据完整性徽章 -->
        <div class="integrityBanner" :data-integrity="activeIntegrity.status" role="status">
          <icon-circle-check v-if="activeIntegrity.status === 'verified'" :size="16" class="statusIcon" aria-hidden="true" />
          <icon-alert-triangle v-else-if="activeIntegrity.status === 'modified'" :size="16" class="statusIcon" aria-hidden="true" />
          <icon-alert-circle v-else :size="16" class="statusIcon" aria-hidden="true" />
          <span class="integrityText">
            {{
              activeIntegrity.status === "verified"
                ? "源数据哈希一致"
                : activeIntegrity.status === "modified"
                  ? "源数据自该版本生成后已发生变更"
                  : "源数据文件缺失"
            }}
          </span>
          <button
            v-if="activeIntegrity.details?.length"
            type="button"
            class="detailToggleBtn"
            @click="showIntegrityDetails = !showIntegrityDetails">
            {{ showIntegrityDetails ? "收起明细" : "查看变更文件明细" }}
          </button>
        </div>

        <transition name="sciPanelDown">
          <div v-if="showIntegrityDetails && activeIntegrity.details?.length" class="integrityTableWrap">
            <table class="integrityTable">
              <thead>
                <tr>
                  <th>文件路径</th>
                  <th>状态</th>
                  <th>预期 SHA-256</th>
                  <th>当前 SHA-256</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="row in activeIntegrity.details" :key="row.path">
                  <td class="mono">{{ row.path }}</td>
                  <td>{{ row.status === "verified" ? "一致" : row.status === "modified" ? "已变更" : "缺失" }}</td>
                  <td class="mono">{{ row.expectedSha256.slice(0, 12) }}</td>
                  <td class="mono">{{ row.actualSha256 ? row.actualSha256.slice(0, 12) : "—" }}</td>
                </tr>
              </tbody>
            </table>
          </div>
        </transition>
      </header>

      <div class="figureBody">
        <!-- 高清图表预览区 -->
        <div v-if="!compareMode" class="previewSection">
          <div class="previewToolbar">
            <span class="sectionSubLabel">高清图表预览 ({{ targetRecord?.version }})</span>
            <div class="previewToolbarActions">
              <div v-if="targetRecord?.svgFile && targetRecord?.previewFile" class="formatSwitch">
                <button type="button" class="fmtBtn" :aria-pressed="previewFormat === 'svg'" @click="previewFormat = 'svg'">SVG</button>
                <button type="button" class="fmtBtn" :aria-pressed="previewFormat === 'png'" @click="previewFormat = 'png'">PNG</button>
              </div>
              <button
                v-if="imageEditor && singlePreviewUrl"
                type="button"
                class="editFigureBtn"
                @click="openFigureEditor(singlePreviewUrl, `${detail.title || detail.figId} ${targetRecord?.version ?? ''}`)">
                <icon-edit :size="13" aria-hidden="true" />
                <span>编辑图片</span>
              </button>
            </div>
          </div>
          <div class="imageStage">
            <img
              v-if="singlePreviewUrl"
              class="figureImg"
              :class="{ isEditable: Boolean(imageEditor) }"
              :src="singlePreviewUrl"
              :alt="`${detail.title} ${targetRecord?.version}`"
              :role="imageEditor ? 'button' : undefined"
              :tabindex="imageEditor ? 0 : undefined"
              :title="imageEditor ? '点击打开图片编辑器' : undefined"
              @click="openFigureEditor(singlePreviewUrl, `${detail.title || detail.figId} ${targetRecord?.version ?? ''}`)"
              @keydown.enter.prevent="openFigureEditor(singlePreviewUrl, `${detail.title || detail.figId} ${targetRecord?.version ?? ''}`)"
              @keydown.space.prevent="openFigureEditor(singlePreviewUrl, `${detail.title || detail.figId} ${targetRecord?.version ?? ''}`)" />
            <span v-else class="noImgHint">该版本暂无预览图像</span>
          </div>
        </div>

        <div v-else class="compareImagesGrid">
          <div class="comparePane">
            <span class="paneLabel tabularNums">基准版 {{ baseRecord?.version }}</span>
            <div class="imageStage compact">
              <img
                v-if="basePreviewUrl"
                class="figureImg"
                :class="{ isEditable: Boolean(imageEditor) }"
                :src="basePreviewUrl"
                :alt="`${detail.title} ${baseRecord?.version}`"
                :role="imageEditor ? 'button' : undefined"
                :tabindex="imageEditor ? 0 : undefined"
                :title="imageEditor ? '点击打开图片编辑器' : undefined"
                @click="openFigureEditor(basePreviewUrl, `${detail.title || detail.figId} ${baseRecord?.version ?? ''}`)"
                @keydown.enter.prevent="openFigureEditor(basePreviewUrl, `${detail.title || detail.figId} ${baseRecord?.version ?? ''}`)"
                @keydown.space.prevent="openFigureEditor(basePreviewUrl, `${detail.title || detail.figId} ${baseRecord?.version ?? ''}`)" />
              <span v-else class="noImgHint">无预览图</span>
            </div>
          </div>
          <div class="comparePane">
            <span class="paneLabel tabularNums">目标版 {{ targetRecord?.version }}</span>
            <div class="imageStage compact">
              <img
                v-if="targetPreviewUrl"
                class="figureImg"
                :class="{ isEditable: Boolean(imageEditor) }"
                :src="targetPreviewUrl"
                :alt="`${detail.title} ${targetRecord?.version}`"
                :role="imageEditor ? 'button' : undefined"
                :tabindex="imageEditor ? 0 : undefined"
                :title="imageEditor ? '点击打开图片编辑器' : undefined"
                @click="openFigureEditor(targetPreviewUrl, `${detail.title || detail.figId} ${targetRecord?.version ?? ''}`)"
                @keydown.enter.prevent="openFigureEditor(targetPreviewUrl, `${detail.title || detail.figId} ${targetRecord?.version ?? ''}`)"
                @keydown.space.prevent="openFigureEditor(targetPreviewUrl, `${detail.title || detail.figId} ${targetRecord?.version ?? ''}`)" />
              <span v-else class="noImgHint">无预览图</span>
            </div>
          </div>
        </div>

        <!-- 环境指纹与溯源行 -->
        <div v-if="targetRecord" class="fingerprintCard">
          <div class="fpRow">
            <span class="fpLabel">生成时间</span>
            <span class="fpValue tabularNums">{{ formatScienceTime(targetRecord.createdAt) }}</span>
          </div>
          <div v-if="targetRecord.interpreter" class="fpRow">
            <span class="fpLabel">运行环境</span>
            <span class="fpValue mono">{{ targetRecord.interpreter }}</span>
          </div>
          <div v-if="packageList.length" class="fpRow">
            <span class="fpLabel">依赖指纹</span>
            <div class="pkgChips">
              <span v-for="pkg in packageList" :key="pkg" class="pkgChip">{{ pkg }}</span>
            </div>
          </div>
          <div v-if="targetRecord.summary" class="fpRow">
            <span class="fpLabel">变更说明</span>
            <span class="fpValue">{{ targetRecord.summary }}</span>
          </div>
        </div>

        <!-- 只读源码 / Diff 视图 -->
        <section class="diffSection" aria-label="只读脚本对照视图">
          <div class="diffHeader">
            <span class="sectionSubLabel">
              {{ showDiffView ? `只读源码 Diff (${effectiveBaseVersion} → ${selectedVersion})` : `当版只读源码 (${selectedVersion})` }}
            </span>
            <div class="diffModeToggle">
              <button
                v-if="diffLines.length"
                type="button"
                class="fmtBtn"
                :aria-pressed="showDiffView"
                @click="showDiffView = true">
                Diff 对照
              </button>
              <button
                type="button"
                class="fmtBtn"
                :aria-pressed="!showDiffView"
                @click="showDiffView = false">
                只读源码
              </button>
            </div>
          </div>

          <div class="codeContainer" tabindex="0">
            <template v-if="showDiffView && diffLines.length">
              <div
                v-for="(line, idx) in diffLines"
                :key="idx"
                class="codeLine"
                :class="line.type">
                <span class="lineNo tabularNums">{{ line.oldLine ?? "" }}</span>
                <span class="lineNo tabularNums">{{ line.newLine ?? "" }}</span>
                <span class="lineMarker" aria-hidden="true">{{ line.type === "add" ? "+" : line.type === "remove" ? "-" : " " }}</span>
                <span class="lineText">{{ line.content }}</span>
              </div>
            </template>
            <template v-else-if="readonlySourceLines.length">
              <div v-for="(line, idx) in readonlySourceLines" :key="idx" class="codeLine context">
                <span class="lineNo tabularNums">{{ idx + 1 }}</span>
                <span class="lineMarker" aria-hidden="true"> </span>
                <span class="lineText">{{ line }}</span>
              </div>
            </template>
            <div v-else class="noSourceHint">当前版本未附带脚本文本</div>
          </div>
        </section>
      </div>

      <!-- 底部只读留痕操作栏 -->
      <footer class="figureFooter">
        <actionButton
          variant="secondary"
          size="medium"
          compactTouch
          :loading="activating"
          :disabled="!selectedVersion || selectedVersion === detail.currentVersion || activating || rerunning"
          @click="activateSelected">
          <icon-check v-if="!activating" :size="15" aria-hidden="true" />
          <span>设为当前激活版本</span>
        </actionButton>

        <actionButton
          variant="brand"
          size="medium"
          compactTouch
          :loading="rerunning"
          :disabled="!selectedVersion || rerunning || activating"
          @click="rerunSelected">
          <icon-player-play v-if="!rerunning" :size="15" aria-hidden="true" />
          <span>基于此版脚本重新运行</span>
        </actionButton>

        <actionButton
          v-if="showOpenInHarness"
          variant="secondary"
          size="medium"
          compactTouch
          @click="openHarnessForWorkspace">
          <icon-terminal-2 :size="15" aria-hidden="true" />
          <span>在 Harness 中打开</span>
        </actionButton>
      </footer>
    </template>

    <component
      :is="imageEditor"
      v-if="imageEditor && figureEditorState"
      v-model:open="figureEditorState.open"
      :src="figureEditorState.src"
      :title="figureEditorState.title"
      :directory="directory"
      @close="figureEditorState = null" />
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import {
  IconAlertCircle,
  IconAlertTriangle,
  IconArrowRight,
  IconChartLine,
  IconCheck,
  IconCircleCheck,
  IconEdit,
  IconPlayerPlay,
  IconTerminal2,
} from "@tabler/icons-vue";
import { isAbortError, scienceApi, scienceErrorMessage, type FigureDetail, type FigureIntegrityStatus } from "../../api";
import { formatScienceTime } from "../../format";
import { useScienceHost } from "../../host";
import { computeLineDiff } from "../../presets";

const host = useScienceHost();
const {
  toast,
  components: { actionButton, selectBox, selectOption, imageEditor },
} = host;

const props = defineProps<{
  directory: string;
  figId: string | null;
}>();

const emit = defineEmits<{ treeRefresh: [] }>();

const loading = ref(false);
const loadError = ref("");
const detail = ref<FigureDetail | null>(null);
const compareMode = ref(false);
const selectedVersion = ref("");
const baseVersion = ref("");
const previewFormat = ref<"svg" | "png">("svg");
const showIntegrityDetails = ref(false);
const showDiffView = ref(true);
const activating = ref(false);
const rerunning = ref(false);
const figureEditorState = ref<{ open: boolean; src: string; title: string } | null>(null);
let controller: AbortController | undefined;

function openFigureEditor(src: string, title: string) {
  if (!imageEditor || !src) return;
  figureEditorState.value = { open: true, src, title: title.trim() || "科研图表" };
}

const showOpenInHarness = computed(() => Boolean(host.harnessAvailable?.value === true && host.openInHarness));

const targetRecord = computed(() => {
  const list = detail.value?.versions ?? [];
  return list.find(item => item.version === selectedVersion.value) ?? list.at(-1);
});

const effectiveBaseVersion = computed(() => {
  if (compareMode.value && baseVersion.value) return baseVersion.value;
  const list = detail.value?.versions ?? [];
  const idx = list.findIndex(item => item.version === targetRecord.value?.version);
  return idx > 0 ? list[idx - 1]!.version : "";
});

const baseRecord = computed(() => {
  const list = detail.value?.versions ?? [];
  return list.find(item => item.version === effectiveBaseVersion.value);
});

const activeIntegrity = computed<FigureIntegrityStatus>(() => {
  return targetRecord.value?.integrity ?? detail.value?.integrity ?? { status: "verified" };
});

const singlePreviewUrl = computed(() => {
  if (!props.figId || !targetRecord.value) return "";
  const file = previewFormat.value === "svg" && targetRecord.value.svgFile
    ? targetRecord.value.svgFile
    : targetRecord.value.previewFile ?? targetRecord.value.svgFile;
  return file ? scienceApi.figureAssetUrl(props.directory, props.figId, targetRecord.value.version, file) : "";
});

const targetPreviewUrl = computed(() => {
  if (!props.figId || !targetRecord.value) return "";
  const file = targetRecord.value.previewFile ?? targetRecord.value.svgFile;
  return file ? scienceApi.figureAssetUrl(props.directory, props.figId, targetRecord.value.version, file) : "";
});

const basePreviewUrl = computed(() => {
  if (!props.figId || !baseRecord.value) return "";
  const file = baseRecord.value.previewFile ?? baseRecord.value.svgFile;
  return file ? scienceApi.figureAssetUrl(props.directory, props.figId, baseRecord.value.version, file) : "";
});

const packageList = computed(() => {
  const pkgs = targetRecord.value?.packages;
  if (!pkgs) return [];
  if (Array.isArray(pkgs)) return pkgs;
  return Object.entries(pkgs).map(([k, v]) => `${k} ${v}`);
});

const diffLines = computed(() => {
  if (detail.value?.scriptDiff?.length) return detail.value.scriptDiff;
  const baseText = baseRecord.value?.scriptContent;
  const targetText = targetRecord.value?.scriptContent ?? detail.value?.scriptContent;
  if (baseText !== undefined && targetText !== undefined && baseRecord.value?.version !== targetRecord.value?.version) {
    return computeLineDiff(baseText, targetText);
  }
  return [];
});

const readonlySourceLines = computed(() => {
  const text = targetRecord.value?.scriptContent ?? detail.value?.scriptContent ?? "";
  return text ? text.split(/\r?\n/) : [];
});

watch(
  () => [props.directory, props.figId] as const,
  ([, nextId]) => {
    selectedVersion.value = "";
    baseVersion.value = "";
    compareMode.value = false;
    showIntegrityDetails.value = false;
    if (nextId) void loadDetail();
    else detail.value = null;
  },
  { immediate: true },
);

watch(diffLines, lines => {
  if (!lines.length) showDiffView.value = false;
});

onBeforeUnmount(() => controller?.abort());

async function loadDetail() {
  if (!props.figId || props.directory.startsWith("guidePreview://")) return;
  controller?.abort();
  controller = new AbortController();
  loading.value = true;
  loadError.value = "";
  try {
    const res = await scienceApi.getFigureDetail(
      props.directory,
      props.figId,
      {
        baseVersion: effectiveBaseVersion.value || undefined,
        targetVersion: selectedVersion.value || undefined,
      },
      controller.signal,
    );
    detail.value = res;
    if (!selectedVersion.value || !res.versions.some(v => v.version === selectedVersion.value)) {
      selectedVersion.value = res.currentVersion || res.versions.at(-1)?.version || "";
    }
    if (!baseVersion.value && res.versions.length >= 2) {
      const idx = res.versions.findIndex(v => v.version === selectedVersion.value);
      baseVersion.value = idx > 0 ? res.versions[idx - 1]!.version : res.versions[0]!.version;
    }
    if (targetRecord.value && !targetRecord.value.svgFile && targetRecord.value.previewFile) {
      previewFormat.value = "png";
    }
  } catch (error) {
    if (isAbortError(error)) return;
    loadError.value = scienceErrorMessage(error, "读取科研图表版本留痕失败");
  } finally {
    loading.value = false;
  }
}

function selectVersion(version: string) {
  selectedVersion.value = version;
  showIntegrityDetails.value = false;
  void loadDetail();
}

function enableCompare() {
  if (!detail.value || detail.value.versions.length < 2) return;
  compareMode.value = true;
  showDiffView.value = true;
  if (!baseVersion.value || baseVersion.value === selectedVersion.value) {
    const idx = detail.value.versions.findIndex(v => v.version === selectedVersion.value);
    baseVersion.value = idx > 0 ? detail.value.versions[idx - 1]!.version : detail.value.versions[0]!.version;
  }
  void loadDetail();
}

async function activateSelected() {
  if (!props.figId || !selectedVersion.value || activating.value) return;
  activating.value = true;
  try {
    const res = await scienceApi.activateFigureVersion(props.directory, props.figId, selectedVersion.value);
    if (detail.value) detail.value.currentVersion = res.currentVersion;
    toast.success(`已将 ${selectedVersion.value} 设为当前激活版本`);
    emit("treeRefresh");
  } catch (error) {
    toast.error(scienceErrorMessage(error, "切换激活版本失败"));
  } finally {
    activating.value = false;
  }
}

async function rerunSelected() {
  if (!props.figId || !selectedVersion.value || rerunning.value) return;
  rerunning.value = true;
  try {
    const res = await scienceApi.rerunFigureVersion(props.directory, props.figId, selectedVersion.value);
    toast.success(`已无损生成新版本 ${res.version.version}`);
    selectedVersion.value = res.version.version;
    await loadDetail();
    emit("treeRefresh");
  } catch (error) {
    toast.error(scienceErrorMessage(error, "重新运行绘图脚本失败"));
  } finally {
    rerunning.value = false;
  }
}

function openHarnessForWorkspace() {
  host.openInHarness?.(props.directory);
}
</script>

<style scoped lang="scss">
.figureInspector {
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

  .figureHeader {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    flex-shrink: 0;
    padding: var(--uiSpace12) var(--uiSpace16);

    .headerTop {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8);

      .titleBlock {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
        min-width: 0;

        .figureTitle {
          margin: 0;
          font-size: var(--uiFontTitleSm);
          line-height: var(--uiLineTitleSm);
          font-weight: 600;
          letter-spacing: -0.006em;
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
        }

        .figureIdTag {
          flex-shrink: 0;
          padding: var(--uiSpace2) var(--uiSpace6);
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillSubtle);
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          font-family: var(--uiFontMono);
          font-variant-numeric: tabular-nums slashed-zero;
        }
      }

      .viewModeSwitch {
        display: inline-flex;
        flex-shrink: 0;
        gap: var(--uiSpace2);
        padding: var(--uiSpace2);
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);

        .modeBtn {
          height: 24px;
          padding: 0 var(--uiSpace12);
          white-space: nowrap;
          flex-shrink: 0;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: transparent;
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          font-weight: 500;
          cursor: pointer;
          transition:
            background-color var(--uiDurationFast) var(--uiEaseStandard),
            color var(--uiDurationFast) var(--uiEaseStandard),
            transform var(--uiDurationInstant) var(--uiEaseStandard);

          &:hover:not(:disabled) { color: var(--uiTextPrimary); }
          &:active:not(:disabled) { transform: scale(0.96); }
          &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
          &:disabled { opacity: 0.4; cursor: not-allowed; }
          &[aria-selected="true"] {
            background: var(--uiBgElevated);
            box-shadow: var(--uiShadowFloat);
            color: var(--uiTextPrimary);
          }
        }
      }
    }

    .timelineRow {
      display: flex;
      flex-wrap: wrap;
      gap: var(--uiSpace6);

      .versionPill {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        height: 26px;
        padding: 0 var(--uiSpace12);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        font-family: var(--uiFontMono);
        font-variant-numeric: tabular-nums slashed-zero;
        cursor: pointer;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationInstant) var(--uiEaseStandard);

        &:hover { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
        &:active { transform: scale(0.96); }
        &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
        &.selected { background: var(--uiFillStrong); color: var(--uiTextPrimary); font-weight: 600; }

        .activeBadge {
          padding: 0 var(--uiSpace4);
          border-radius: var(--uiRadiusFull);
          background: var(--uiBrandFill);
          color: var(--uiTextOnBrand);
          font-family: var(--uiFontSans);
        }
      }
    }

    .comparePickers {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);

      .pickerItem {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);
        width: 150px;

        .pickerLabel {
          flex-shrink: 0;
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
        }
      }

      .compareArrow { color: var(--uiTextTertiary); }
    }

    .integrityBanner {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      padding: var(--uiSpace6) var(--uiSpace12);
      border-radius: var(--uiRadiusSm);
      font-size: var(--uiFontLabel);

      &[data-integrity="verified"] {
        background: var(--uiSuccessTint);
        color: var(--uiSuccessText);
        .statusIcon { color: var(--uiSuccessIcon); }
      }

      &[data-integrity="modified"] {
        background: var(--uiWarningTint);
        color: var(--uiWarningText);
        .statusIcon { color: var(--uiWarningIcon); }
      }

      &[data-integrity="missing"] {
        background: var(--uiDangerTint);
        color: var(--uiDangerText);
        .statusIcon { color: var(--uiDangerIcon); }
      }

      .integrityText { flex: 1; font-weight: 500; }

      .detailToggleBtn {
        border: 0;
        padding: var(--uiSpace2) var(--uiSpace8);
        border-radius: var(--uiRadiusFull);
        background: var(--uiBgElevated);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontCaption);
        cursor: pointer;
      }
    }

    .integrityTableWrap {
      overflow-x: auto;
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillSubtle);
      padding: var(--uiSpace6);

      .integrityTable {
        width: 100%;
        border-collapse: collapse;
        font-size: var(--uiFontCaption);

        th,
        td {
          padding: var(--uiSpace4) var(--uiSpace6);
          text-align: left;
          border-bottom: 1px solid var(--uiBorderSubtle);
        }

        .mono { font-family: var(--uiFontMono); font-variant-numeric: tabular-nums slashed-zero; }
      }
    }
  }

  .figureBody {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--uiSpace16);

    .sectionSubLabel {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      font-weight: 600;
    }

    .previewSection {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace6);

      .previewToolbar {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace8);

        .previewToolbarActions {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace6);
        }

        .editFigureBtn {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          height: 26px;
          padding: 0 var(--uiSpace10);
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillDefault);
          color: var(--uiTextSecondary);
          font: inherit;
          font-size: var(--uiFontCaption);
          cursor: pointer;

          &:hover {
            background: var(--uiFillStrong);
            color: var(--uiTextPrimary);
          }

          &:focus-visible {
            outline: none;
            background: var(--uiFocusPlate);
            color: var(--uiTextPrimary);
          }
        }
      }
    }

    .formatSwitch,
    .diffModeToggle {
      display: inline-flex;
      gap: var(--uiSpace2);
      padding: var(--uiSpace2);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);

      .fmtBtn {
        height: 22px;
        padding: 0 var(--uiSpace8);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        cursor: pointer;

        &:hover { color: var(--uiTextPrimary); }
        &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
        &[aria-pressed="true"] {
          background: var(--uiBgElevated);
          box-shadow: var(--uiShadowFloat);
          color: var(--uiTextPrimary);
        }
      }
    }

    .compareImagesGrid {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: var(--uiSpace12);

      .comparePane {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace4);

        .paneLabel {
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          font-weight: 600;
          font-variant-numeric: tabular-nums slashed-zero;
        }
      }
    }

    .imageStage {
      display: flex;
      align-items: center;
      justify-content: center;
      min-height: 180px;
      max-height: 320px;
      padding: var(--uiSpace8);
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgFixedWhite);
      box-shadow: none;
      overflow: hidden;

      &.compact {
        min-height: 140px;
        max-height: 220px;
      }

      .figureImg {
        max-width: 100%;
        max-height: 100%;
        object-fit: contain;
        border-radius: var(--uiRadiusSm);

        &.isEditable {
          cursor: zoom-in;
        }
      }

      .noImgHint {
        color: var(--uiTextTertiary);
        font-size: var(--uiFontLabel);
      }
    }

    .fingerprintCard {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace6);
      padding: var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      font-size: var(--uiFontLabel);

      .fpRow {
        display: flex;
        align-items: flex-start;
        gap: var(--uiSpace12);

        .fpLabel {
          flex-shrink: 0;
          width: 64px;
          color: var(--uiTextTertiary);
        }

        .fpValue {
          flex: 1;
          min-width: 0;
          color: var(--uiTextPrimary);
          overflow-wrap: anywhere;
        }

        .mono { font-family: var(--uiFontMono); font-variant-numeric: tabular-nums slashed-zero; }
        .pkgChips {
          display: flex;
          flex-wrap: wrap;
          gap: var(--uiSpace4);

          .pkgChip {
            padding: 0 var(--uiSpace6);
            border-radius: var(--uiRadiusFull);
            background: var(--uiBgElevated);
            color: var(--uiTextSecondary);
            font-size: var(--uiFontCaption);
            font-family: var(--uiFontMono);
            font-variant-numeric: tabular-nums slashed-zero;
          }
        }
      }
    }

    .diffSection {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace8);

      .diffHeader {
        display: flex;
        align-items: center;
        justify-content: space-between;
      }

      .codeContainer {
        max-height: 300px;
        overflow: auto;
        padding: var(--uiSpace8) 0;
        border-radius: var(--uiRadiusMd);
        background: var(--uiBgNode);
        box-shadow: none;
        font-family: var(--uiFontMono);
        font-size: var(--uiFontMonoSize);
        line-height: var(--uiLineMono);

        &:focus-visible {
          outline: none;
          background: var(--uiBgElevated);
        }

        .codeLine {
          display: flex;
          align-items: baseline;
          gap: var(--uiSpace6);
          padding: 0 var(--uiSpace8);
          white-space: pre;

          &.add {
            background: var(--uiDiffAddTint);
            color: var(--uiDiffAddText);
          }

          &.remove {
            background: var(--uiDiffDelTint);
            color: var(--uiDiffDelText);
          }

          .lineNo {
            flex-shrink: 0;
            width: 3ch;
            color: var(--uiTextTertiary);
            text-align: right;
            font-variant-numeric: tabular-nums slashed-zero;
            user-select: none;
          }

          .lineMarker {
            flex-shrink: 0;
            width: 1ch;
            user-select: none;
          }

          .lineText {
            flex: 1;
            min-width: 0;
          }
        }

        .noSourceHint {
          padding: var(--uiSpace16);
          color: var(--uiTextTertiary);
          text-align: center;
          font-family: var(--uiFontSans);
        }
      }
    }
  }

  .figureFooter {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
    flex-shrink: 0;
    padding: var(--uiSpace12) var(--uiSpace16);
    background: var(--uiBgSurface);
  }
}

.tabularNums { font-variant-numeric: tabular-nums slashed-zero; }
</style>
