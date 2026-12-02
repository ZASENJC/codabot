<template>
  <el-dialog v-model="visible" title="拉片报告" width="600px" alignCenter appendToBody destroyOnClose>
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="info"><icon-movie /></span>
      <span :id="titleId" :class="titleClass">拉片报告</span>
      <span class="dialogSubtitle">{{ result.scenes.length }} 个镜头 · {{ formatSceneTime(result.duration) }}</span>
    </template>
    <div class="analysisReport nodrag nopan nowheel" @pointerdown.stop @mousedown.stop @dblclick.stop @keydown.stop>
      <div class="reportToolbar">
        <div class="reportFacts">
          <span class="shotCount"><icon-movie :size="16" />{{ result.scenes.length }} 个镜头</span>
          <span><icon-clock :size="15" />{{ formatSceneTime(result.duration) }}</span>
          <span>{{ result.width }} × {{ result.height }}</span>
          <span v-if="result.audio"><icon-wave-sine :size="15" />原音轨</span>
        </div>
        <el-button v-if="manifestUrl" class="downloadButton" tag="a" :href="manifestUrl" download="sceneManifest.json" :icon="IconDownload" text size="small">下载清单</el-button>
      </div>
      <el-alert v-if="manifestError" :title="manifestError" type="error" :closable="false" showIcon />
      <el-alert v-if="result.ai?.overviewError" :title="`整段归纳未完成：${result.ai.overviewError}`" type="warning" :closable="false" showIcon />
      <el-tabs v-model="activeTab" class="reportTabs" :class="{ singleView: !result.overview }">
        <el-tab-pane label="镜头明细" name="scenes">
          <div class="sceneLayout">
            <el-scrollbar class="sceneNavigation" height="var(--sceneListHeight, min(56vh, 540px))">
              <nav class="sceneList" aria-label="镜头列表">
                <button
                  v-for="scene in result.scenes"
                  :key="scene.index"
                  class="sceneItem"
                  :class="{ selected: selectedScene?.index === scene.index }"
                  type="button"
                  :aria-pressed="selectedScene?.index === scene.index"
                  :aria-label="`查看镜头 S${String(scene.index).padStart(2, '0')}`"
                  @click="selectedIndex = scene.index">
                  <span class="sceneItemHeading"><span class="sceneNumber">S{{ String(scene.index).padStart(2, '0') }}</span><span class="sceneDuration">{{ (scene.end - scene.start).toFixed(2) }} 秒</span></span>
                  <span class="sceneRange">{{ formatSceneTime(scene.start) }} – {{ formatSceneTime(scene.end) }}</span>
                  <span v-if="scene.annotation" class="sceneCaption">{{ scene.annotation.description }}</span>
                </button>
              </nav>
            </el-scrollbar>
            <el-scrollbar ref="detailScroll" class="sceneDetailScroll" height="var(--sceneDetailHeight, min(56vh, 540px))">
              <div v-if="selectedScene" class="sceneDetail" :class="{ hasAnnotation: !!selectedScene.annotation }">
                <div class="sceneHeading">
                  <div class="sceneTitle">
                    <h3>镜头 S{{ String(selectedScene.index).padStart(2, '0') }}</h3>
                    <span>{{ formatSceneTime(selectedScene.start) }} – {{ formatSceneTime(selectedScene.end) }}</span>
                  </div>
                  <el-radio-group v-if="selectedScene.image && selectedScene.video" v-model="previewKind" size="small" aria-label="镜头预览类型">
                    <el-radio-button value="image">关键帧</el-radio-button>
                    <el-radio-button value="video">视频片段</el-radio-button>
                  </el-radio-group>
                </div>
                <div v-if="previewFile" class="previewStage">
                  <p v-if="previewError" class="previewMessage" role="alert">{{ previewError }}</p>
                  <img v-else-if="previewUrl && previewFile.mimeType === 'image/jpeg'" :key="previewUrl" :src="previewUrl" :alt="`镜头 S${String(selectedScene.index).padStart(2, '0')} 关键帧`" @error="previewError = '关键帧无法预览，文件可能已被移动或删除'" />
                  <video v-else-if="previewUrl" ref="previewVideo" :key="previewUrl" :src="previewUrl" controls playsinline preload="metadata" :aria-label="`镜头 S${String(selectedScene.index).padStart(2, '0')} 视频片段`" @error="previewError = '视频片段无法预览，文件可能已被移动或删除'" />
                  <p v-else class="previewMessage" role="status">正在读取画面…</p>
                </div>
                <div v-if="selectedScene.annotation" class="sceneAnnotation">
                  <div class="annotationFacts">
                    <span>{{ selectedScene.annotation.shotSize }}</span>
                    <span>{{ selectedScene.annotation.cameraAngle }}</span>
                  </div>
                  <p class="sceneDescription">{{ selectedScene.annotation.description }}</p>
                  <div class="movementDetail"><span class="detailLabel">镜头运动</span><p>{{ selectedScene.annotation.movement }}</p></div>
                </div>
              </div>
            </el-scrollbar>
          </div>
        </el-tab-pane>
        <el-tab-pane v-if="result.overview" label="整段分析" name="overview">
          <el-scrollbar height="min(56vh, 540px)">
            <div class="overviewBody">
              <section class="overviewLead">
                <h3><icon-sparkles :size="17" />整体概述</h3>
                <p>{{ result.overview.summary }}</p>
              </section>
              <section class="overviewSection"><h3>叙事结构</h3><p>{{ result.overview.narrative }}</p></section>
              <section class="overviewSection"><h3>节奏分析</h3><p>{{ result.overview.rhythm }}</p></section>
              <section class="overviewSection"><h3>剪辑方式</h3><p>{{ result.overview.editing }}</p></section>
              <section v-if="result.overview.focusResponse" class="overviewSection">
                <h3>分析重点</h3>
                <div><p v-if="result.ai?.focus" class="focusQuestion">{{ result.ai.focus }}</p><p>{{ result.overview.focusResponse }}</p></div>
              </section>
            </div>
          </el-scrollbar>
        </el-tab-pane>
      </el-tabs>
    </div>
  </el-dialog>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { ElAlert, ElButton, ElDialog, ElRadioButton, ElRadioGroup, ElScrollbar, ElTabPane, ElTabs } from "element-plus";
import { IconClock, IconDownload, IconMovie, IconSparkles, IconWaveSine } from "@tabler/icons-vue";
import { useNodeFiles } from "@coda/nodes-scaffold/workspaceFiles";
import type { NodeMediaValue } from "@coda/nodes-scaffold/values";
import type { AnalysisResult } from "./videoAnalysis";
import { formatSceneTime } from "./resultNodes";

const props = defineProps<{ result: AnalysisResult }>();
const visible = defineModel<boolean>({ required: true });
const files = useNodeFiles();
const activeTab = ref("scenes");
const selectedIndex = ref(0);
const previewKind = ref("image");
const previewVideo = ref<HTMLVideoElement>();
const detailScroll = ref<InstanceType<typeof ElScrollbar>>();
const selectedScene = computed(() => props.result.scenes.find(scene => scene.index === selectedIndex.value) ?? props.result.scenes[0]);
const previewFile = computed<NodeMediaValue | undefined>(() => {
  const scene = selectedScene.value;
  if (!visible.value || activeTab.value !== "scenes" || !scene) return;
  if (scene.video && (previewKind.value === "video" || !scene.image)) return { url: scene.video, mimeType: "video/mp4" };
  if (scene.image) return { url: scene.image, mimeType: "image/jpeg" };
});
const previewError = ref("");
const manifestError = ref("");
watch(previewFile, () => {
  previewVideo.value?.pause();
  previewError.value = "";
}, { flush: "sync" });
onBeforeUnmount(() => previewVideo.value?.pause());
// ACT: 仅加载当前选中的画面，切换镜头或关闭报告时由宿主释放文件 URL。
const previewUrl = files.useFileUrl(previewFile, () => { previewError.value = "画面读取失败，文件可能已被移动或删除"; });
const manifestUrl = files.useFileUrl(
  computed(() => visible.value ? { url: props.result.manifest, mimeType: "application/json" } : undefined),
  () => { manifestError.value = "拉片清单读取失败，文件可能已被移动或删除"; },
);
watch(selectedScene, scene => {
  if (scene && !(previewKind.value === "image" ? scene.image : scene.video)) previewKind.value = scene.image ? "image" : "video";
  detailScroll.value?.setScrollTop(0);
});
watch(visible, open => {
  if (!open) return;
  selectedIndex.value = props.result.scenes[0]?.index ?? 0;
  previewKind.value = "image";
  activeTab.value = props.result.overview ? "overview" : "scenes";
  manifestError.value = "";
});
watch(() => props.result.overview, overview => {
  if (!overview && activeTab.value === "overview") activeTab.value = "scenes";
});
</script>

<style scoped lang="scss">
.analysisReport {
  color: var(--uiTextPrimary);

  .reportToolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: var(--uiSpace10) var(--uiSpace16);
    margin: 0 0 var(--uiSpace12);

    .reportFacts {
      display: flex;
      align-items: center;
      flex-wrap: wrap;
      gap: var(--uiSpace8) 18px;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      font-variant-numeric: tabular-nums;

      span { display: inline-flex; align-items: center; gap: var(--uiSpace6); }
      .shotCount { color: var(--uiTextPrimary); font-weight: 500; }
    }

    .downloadButton { margin: 0; text-decoration: none; }
  }

  > .el-alert { margin-bottom: var(--uiSpace12); }

  .reportTabs {
    :deep(.el-tabs__header) { margin-bottom: var(--uiSpace16); }
    :deep(.el-tabs__nav-wrap::after) { height: 1px; background: var(--uiBorderSubtle); }
    &.singleView :deep(.el-tabs__header) { display: none; }
  }

  .sceneLayout {
    --sceneListHeight: 148px;
    --sceneDetailHeight: min(44vh, 420px);
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--uiSpace16);

    .sceneNavigation {
      .sceneList {
        display: grid;
        grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
        align-content: start;
        gap: var(--uiSpace6);
        padding: 0 var(--uiSpace8) var(--uiSpace8) 0;

        .sceneItem {
          min-width: 0;
          padding: var(--uiSpace10);
          border: 0;
          border-radius: var(--uiRadiusMd);
          background: transparent;
          color: var(--uiTextPrimary);
          font: inherit;
          text-align: left;
          cursor: pointer;
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

          &:hover { background: var(--uiFillDefault); }
          &.selected { background: var(--uiBrandTint); }
          &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }

          .sceneItemHeading {
            display: flex; align-items: center; justify-content: space-between; gap: var(--uiSpace8);
            .sceneNumber { font-size: var(--uiFontBodySm); font-weight: 600; font-variant-numeric: tabular-nums; }
            .sceneDuration { font-size: var(--uiFontLabel); color: var(--uiTextSecondary); font-variant-numeric: tabular-nums; }
          }
          .sceneRange { display: block; margin-top: var(--uiSpace6); font-size: var(--uiFontCaption); color: var(--uiTextSecondary); white-space: nowrap; font-variant-numeric: tabular-nums; }
          .sceneCaption { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; margin-top: var(--uiSpace8); font-size: var(--uiFontLabel); color: var(--uiTextSecondary); }
        }
      }
    }

    .sceneDetailScroll { min-width: 0; }

    .sceneDetail {
      padding: 0 var(--uiSpace8) var(--uiSpace4) 0;

      .sceneHeading {
        display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: var(--uiSpace12); margin: 0 0 var(--uiSpace12);
        .sceneTitle {
          h3 { margin: 0 0 var(--uiSpace6); font-size: var(--uiFontTitleSm); font-weight: 600; color: var(--uiTextPrimary); }
          > span { color: var(--uiTextSecondary); font-size: var(--uiFontLabel); font-variant-numeric: tabular-nums; }
        }
      }

      .previewStage {
        display: flex;
        align-items: center;
        justify-content: center;
        height: min(320px, calc(44vh - 72px));
        min-height: 160px;
        overflow: hidden;
        border: 0;
        border-radius: var(--uiRadiusMd);
        background: var(--uiFillSubtle);
        box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);

        img, video { display: block; width: 100%; height: 100%; object-fit: contain; }
        .previewMessage { margin: 0; padding: var(--uiSpace24); text-align: center; color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); }
      }

      &.hasAnnotation .previewStage { height: clamp(180px, 28vh, 260px); }

      .sceneAnnotation {
        margin-top: var(--uiSpace16);
        overflow-wrap: anywhere;

        .annotationFacts {
          display: flex; flex-wrap: wrap; gap: var(--uiSpace8); margin-bottom: var(--uiSpace12);
          span { padding: 4px var(--uiSpace8); border-radius: var(--uiRadiusSm); background: var(--uiFillSubtle); color: var(--uiTextSecondary); font-size: var(--uiFontLabel); }
        }
        p { margin: 0; font-size: var(--uiFontBody); line-height: 1.8; white-space: pre-wrap; }
        .movementDetail {
          display: flex; flex-direction: column; gap: var(--uiSpace6);
          margin-top: var(--uiSpace16); padding-top: var(--uiSpace16); border-top: 1px solid var(--uiBorderSubtle);
          .detailLabel { font-size: var(--uiFontLabel); color: var(--uiTextSecondary); }
        }
      }
    }
  }

  .overviewBody {
    padding: var(--uiSpace2) var(--uiSpace8) var(--uiSpace8) 0;
    overflow-wrap: anywhere;

    h3 { margin: 0; color: var(--uiTextPrimary); font-size: var(--uiFontTitleSm); font-weight: 600; }
    p { margin: 0; font-size: var(--uiFontBody); line-height: 1.9; white-space: pre-wrap; }
    .overviewLead {
      padding: 0 0 var(--uiSpace20);
      h3 { display: flex; align-items: center; gap: var(--uiSpace8); margin-bottom: var(--uiSpace10); }
    }
    .overviewSection {
      display: grid; grid-template-columns: minmax(0, 1fr); gap: var(--uiSpace8);
      padding: 18px 0; border-top: 1px solid var(--uiBorderSubtle);
      .focusQuestion { margin-bottom: var(--uiSpace10); padding-left: var(--uiSpace12); border-left: 2px solid var(--uiBorderDefault); color: var(--uiTextSecondary); }
    }
  }
}
</style>
