<template>
  <el-dialog :modelValue="true" class="exploreDetailDialog" :title="detail?.title || '作品详情'" width="600px" alignCenter appendToBody destroyOnClose :closeOnClickModal="!cloning" :closeOnPressEscape="!cloning" :showClose="!cloning" @update:modelValue="!$event && emit('close')">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="brand"><icon-video aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">{{ detail?.title || "作品详情" }}</span>
      <span v-if="detail?.author.name" class="dialogSubtitle">{{ detail.author.name }}</span>
    </template>
    <div class="projectDetail">
      <div class="videoStage">
        <div v-if="loading" class="detailLoading" role="status" aria-live="polite">正在加载作品…</div>
        <div v-else-if="loadError" class="detailLoading" role="alert">
          <span>{{ loadError }}</span>
          <el-button @click="loadDetail">重试</el-button>
        </div>
        <div v-else-if="videoFailed" class="detailLoading" role="alert">
          <span>视频加载失败，请重试</span>
          <el-button @click="videoFailed = false">重试</el-button>
        </div>
        <videoPlayer v-else-if="detail?.videoUrl" :key="detail.videoUrl" class="detailPlayer" :src="detail.videoUrl" :label="detail.title" autoplay muted :active="!processVisible" @error="videoFailed = true" />
        <div v-else-if="detail" class="detailLoading" role="status">该作品暂未提供可播放的视频</div>
      </div>
      <div v-if="detail" class="detailContent">
        <p v-if="detail.description" class="description">{{ detail.description }}</p>
        <div class="author">
          <el-avatar :size="28" :src="detail.author.avatarUrl">{{ detail.author.name.slice(0, 1) }}</el-avatar>
          <span>{{ detail.author.name }}</span>
        </div>
        <p v-if="actionError" class="actionError" role="alert">{{ actionError }}</p>
      </div>
    </div>
    <template #footer>
      <el-button :disabled="cloning" @click="emit('close')">返回探索</el-button>
      <el-button v-if="detail" :icon="IconShare" :loading="sharing" :disabled="cloning" @click="shareProject">分享</el-button>
      <el-button v-if="detail" type="primary" :icon="IconTopologyStar3" :loading="processLoading" :disabled="cloning" @click="showProcess">查看制作过程</el-button>
    </template>
  </el-dialog>
  <exploreProcess v-if="process" v-model="processVisible" :process="process" :title="detail?.title" :busy="cloning">
    <p v-if="cloneStatus" class="cloneStatus" role="status" aria-live="polite">{{ cloneStatus }}</p>
    <p v-if="cloneError" class="cloneError" role="alert">{{ cloneError }}</p>
    <template #footer>
      <el-button :disabled="cloning" @click="processVisible = false">返回作品详情</el-button>
      <el-button type="primary" :icon="IconCopy" :loading="cloning" @click="cloneProject">克隆项目</el-button>
    </template>
  </exploreProcess>
  <workspacePicker ref="directoryPicker" hideTrigger />
</template>

<script setup lang="ts">
import axios from "axios";
import { onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { ElMessage } from "element-plus";
import { IconShare, IconTopologyStar3, IconCopy, IconVideo } from "@tabler/icons-vue";
import exploreApi, { type TfExploreDetail, type TfExploreProcess, type TfExploreProject } from "./api";
import { writeClipboardText } from "@/lib/clipboard";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import { useWorkspaceStore } from "@/stores/workspace";
import videoPlayer from "@/components/videoPlayer.vue";
import workspacePicker from "../workspacePicker.vue";
import exploreProcess from "./exploreProcess.vue";

const props = defineProps<{ projectId: string }>();
const emit = defineEmits<{ close: []; updated: [project: TfExploreProject] }>();
const workspace = useWorkspaceStore();
const directoryPicker = ref<InstanceType<typeof workspacePicker>>();
const videoFailed = ref(false);
const detail = shallowRef<TfExploreDetail>();
const process = shallowRef<TfExploreProcess>();
const loading = ref(false);
const loadError = ref("");
const actionError = ref("");
const sharing = ref(false);
const processLoading = ref(false);
const processVisible = ref(false);
const cloning = ref(false);
const cloneStatus = ref("");
const cloneError = ref("");
let controller = new AbortController();

function errorMessage(error: unknown, fallback: string) {
  return axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message || fallback : error instanceof Error ? error.message : fallback;
}

async function loadDetail() {
  controller.abort();
  controller = new AbortController();
  const { signal } = controller;
  detail.value = undefined;
  process.value = undefined;
  processVisible.value = false;
  processLoading.value = false;
  actionError.value = "";
  loadError.value = "";
  videoFailed.value = false;
  loading.value = true;
  try {
    const project = await exploreApi.getExploreProject(props.projectId, { signal });
    if (signal.aborted) return;
    detail.value = project;
    emit("updated", project);
  } catch (error) {
    if (!signal.aborted) loadError.value = errorMessage(error, "加载作品详情失败");
  } finally {
    if (!signal.aborted) loading.value = false;
  }
}

async function shareProject() {
  if (!detail.value || sharing.value) return;
  sharing.value = true;
  actionError.value = "";
  try {
    await writeClipboardText(detail.value.shareUrl);
    ElMessage.success("分享链接已复制");
  } catch (error) {
    actionError.value = errorMessage(error, "复制分享链接失败");
  } finally {
    sharing.value = false;
  }
}

async function showProcess() {
  if (!detail.value || processLoading.value) return;
  if (process.value) { processVisible.value = true; return; }
  const { signal } = controller;
  processLoading.value = true;
  actionError.value = "";
  try {
    const result = await exploreApi.getExploreProcess(detail.value.id, { signal });
    if (signal.aborted) return;
    process.value = result;
    processVisible.value = true;
  } catch (error) {
    if (!signal.aborted) actionError.value = errorMessage(error, "加载制作过程失败");
  } finally {
    if (!signal.aborted) processLoading.value = false;
  }
}

async function cloneProject() {
  const project = detail.value;
  if (!project || cloning.value) return;
  const { signal } = controller;
  cloning.value = true;
  cloneStatus.value = "";
  cloneError.value = "";
  try {
    const parentDirectory = await directoryPicker.value?.chooseDirectory();
    if (!parentDirectory || signal.aborted) return;
    cloneStatus.value = "正在下载项目…";
    const { downloadUrl } = await exploreApi.getExploreDownload(project.id, { signal });
    signal.throwIfAborted();
    const { directory } = await useWorkspaceFiles(parentDirectory).cloneProject({ url: downloadUrl, name: project.title }, signal);
    cloneStatus.value = `已下载到 ${directory}`;
    await workspace.addProject(directory, project.title);
    cloneStatus.value = `已添加到项目列表 · ${directory}`;
    ElMessage.success("项目已克隆并添加到项目列表");
  } catch (error) {
    if (!signal.aborted) cloneError.value = errorMessage(error, "克隆项目失败");
  } finally {
    if (!signal.aborted) cloning.value = false;
  }
}

watch(() => props.projectId, loadDetail, { immediate: true });
onBeforeUnmount(() => controller.abort());
</script>

<style scoped lang="scss">
.projectDetail {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);

  .videoStage {
    position: relative;
    display: flex;
    justify-content: center;
    align-items: center;
    aspect-ratio: 16 / 9;
    max-height: 320px;
    min-height: 200px;
    overflow: hidden;
    border-radius: var(--uiRadiusMd);
    background: var(--uiOnNodeSolid);

    .detailPlayer { width: 100%; height: 100%; }

    .detailLoading {
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace12);
      padding: var(--uiSpace24);
      color: var(--uiTextSecondary);
      text-align: center;
    }
  }

  .detailContent {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);

    .description {
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      white-space: pre-wrap;
      overflow-wrap: anywhere;
    }

    .author {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      min-width: 0;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);

      .el-avatar { flex-shrink: 0; }
      span { overflow-wrap: anywhere; }
    }

    .actionError {
      margin: 0;
      color: var(--uiDangerText);
      font-size: var(--uiFontLabel);
      overflow-wrap: anywhere;
    }
  }
}

.cloneStatus {
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  overflow-wrap: anywhere;
}

.cloneError {
  margin: 0;
  color: var(--uiDangerText);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  overflow-wrap: anywhere;
}
</style>
