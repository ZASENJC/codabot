<template>
  <div class="guideWorkbench" :aria-busy="busy">
    <workMark class="workbenchMark" :size="44" />
    <div class="workbenchText">
      <strong id="guideWorkbenchTitle">Coda for Work 工作台</strong>
      <span>{{ description }}</span>
      <span v-if="downloadError" class="workbenchError" role="alert">{{ downloadError }}</span>
    </div>
    <span v-if="workbenchAvailable" class="readyTag" role="status"><icon-circle-check :size="16" aria-hidden="true" />已就绪</span>
    <button
      v-else
      type="button"
      class="setUpButton"
      :disabled="busy"
      :aria-busy="busy"
      aria-describedby="guideWorkbenchTitle"
      @click="setUp">
      <icon-loader-2 v-if="busy" class="spinning" :size="18" aria-hidden="true" />
      <icon-download v-else :size="18" aria-hidden="true" />
      <span>{{ actionLabel }}</span>
    </button>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { toast } from "@/components/ui/toast";
import { IconCircleCheck, IconDownload, IconLoader2 } from "@tabler/icons-vue";
import workMark from "@/components/bot/workMark.vue";
import { workbenchAvailable, workbenchEnabled } from "@/lib/appMode";
import { setWorkbenchEnabled } from "@/lib/modeRoute";
import { downloadWorkbench, workbenchDownloadable, workbenchInstalled, workbenchState } from "@/lib/workbenchState";

// 一键配置 Work：工作台被关掉时先打开开关，未下载时再下载与本版本一致的签名包（与「设置 → 模块」同一套接口）。
// 下载在服务端后台进行，状态由 workbenchState 定时刷新，完成后 workbenchAvailable 变为可用。
const switching = ref(false);
const downloading = computed(() => Boolean(workbenchState.value?.downloading));
const busy = computed(() => switching.value || downloading.value);
const downloadError = computed(() => downloading.value ? undefined : workbenchState.value?.error);

const description = computed(() => workbenchDownloadable
  ? "画布、文件面板、素材库与内置 Agent。按需下载与当前版本一致的签名包，之后可在「设置 → 模块」关闭或删除。"
  : "画布、文件面板、素材库与内置 Agent 已随应用提供，之后可在「设置 → 模块」关闭。");

const actionLabel = computed(() => {
  if (downloading.value) return "正在下载";
  if (workbenchInstalled.value) return "启用";
  return downloadError.value ? "重新下载" : "下载并启用";
});

async function setUp() {
  if (busy.value) return;
  switching.value = true;
  try {
    if (!workbenchEnabled.value && !await setWorkbenchEnabled(true)) return;
    if (!workbenchInstalled.value) await downloadWorkbench();
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "工作台设置失败，请重试");
  } finally {
    switching.value = false;
  }
}
</script>

<style scoped lang="scss">
// 参考图中带开关或下载按钮的浅灰内嵌卡片：实心按钮只给“下载”这一类动作，用品牌主按钮色。
.guideWorkbench {
  display: flex;
  align-items: center;
  gap: var(--uiSpace16);
  padding: var(--uiSpace16) var(--uiSpace20);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  .workbenchMark { flex-shrink: 0; }

  .workbenchText {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: var(--uiSpace2);
    min-width: 0;

    strong { color: var(--uiTextPrimary); font-size: var(--uiFontTitleSm); font-weight: 600; line-height: var(--uiLineTitleSm); }
    span { color: var(--uiTextTertiary); font-size: var(--uiFontLabel); line-height: var(--uiLineLabel); }
    .workbenchError { color: var(--uiDangerText); }
  }

  .readyTag {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace6);
    padding: var(--uiSpace6) var(--uiSpace12);
    border-radius: var(--uiRadiusFull);
    background: var(--uiSuccessTint);
    color: var(--uiSuccessText);
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    line-height: var(--uiLineBodySm);

    svg { color: var(--uiSuccessIcon); }
  }

  .setUpButton {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace6);
    height: 40px;
    padding: 0 var(--uiSpace16);
    border: none;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrandFill);
    box-shadow: var(--uiBrandRim);
    color: var(--uiTextOnBrand);
    font: inherit;
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

    &:hover:not(:disabled) { background: var(--uiBrandFillHover); }
    &:active:not(:disabled) { transform: scale(0.97); }
    &:focus-visible { outline: none; background: var(--uiBrandFillPressed); }
    &:disabled { cursor: default; opacity: 0.72; }
  }

  .spinning { animation: spin 0.9s linear infinite; }
}

@keyframes spin {
  to { transform: rotate(360deg); }
}

@media (max-width: 520px) {
  .guideWorkbench { flex-wrap: wrap; }
}
</style>
