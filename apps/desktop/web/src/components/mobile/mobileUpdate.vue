<template>
  <modalDialog v-model="mobileUpdateVisible" class="mobileUpdateDialog" width="420px" alignCenter>
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" :data-tone="mobileUpdateChecking || available ? 'brand' : mobileUpdateError ? 'warning' : 'success'">
        <spinnerIcon v-if="mobileUpdateChecking" :size="20" aria-hidden="true" />
        <icon-download v-else-if="available" aria-hidden="true" />
        <icon-alert-circle v-else-if="mobileUpdateError" aria-hidden="true" />
        <icon-circle-check v-else aria-hidden="true" />
      </span>
      <span :id="titleId" :class="titleClass">{{ title }}</span>
      <span class="dialogSubtitle">版本更新</span>
    </template>
    <div class="updateResult" aria-live="polite" :aria-busy="mobileUpdateChecking">
      <p v-if="!available" class="dialogMessage">{{ message }}</p>
      <template v-else-if="update">
        <div class="versionComparison">
          <div class="versionItem"><span>当前版本</span><strong>v{{ update.current }}</strong><span class="settingTag">{{ getVersionStageLabel(update.current) }}</span></div>
          <icon-arrow-right class="versionArrow" :size="18" aria-hidden="true" />
          <div class="versionItem"><span>最新版本</span><strong>v{{ update.version }}</strong><span class="settingTag">{{ getVersionStageLabel(update.version) }}</span></div>
        </div>
        <p v-if="meta" class="updateMeta">{{ meta }}</p>
        <section class="releaseNotes" tabindex="0" aria-label="更新内容">
          <messageMarkdown v-if="update.notes?.trim()" :content="update.notes" />
          <p v-else class="emptyNotes">这个版本暂未提供更新说明。</p>
        </section>
      </template>
    </div>
    <template #footer>
      <actionButton variant="secondary" size="medium" compactTouch @click="mobileUpdateVisible = false">{{ available ? "稍后" : "关闭" }}</actionButton>
      <actionButton v-if="available && update?.url" variant="brand" size="medium" compactTouch :href="update.url" target="_blank" rel="noopener noreferrer" @click="mobileUpdateVisible = false">下载新版</actionButton>
      <actionButton v-else-if="mobileUpdateError" variant="ink" size="medium" compactTouch :loading="mobileUpdateChecking" @click="retry">重新检查</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, defineAsyncComponent } from "vue";
import { IconAlertCircle, IconArrowRight, IconCircleCheck, IconDownload } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import { getVersionStageLabel } from "@/lib/versionStage";
import { checkMobileUpdate, mobileUpdate, mobileUpdateChecking, mobileUpdateError, mobileUpdateVisible } from "@/lib/mobileUpdate";

const messageMarkdown = defineAsyncComponent(() => import("@/components/messageMarkdown.vue"));
const update = computed(() => mobileUpdate.value);
const available = computed(() => !mobileUpdateChecking.value && update.value?.available === true);
const title = computed(() => mobileUpdateChecking.value ? "正在检查更新" : available.value ? "发现新版本" : mobileUpdateError.value ? "检查更新失败" : "已是最新版本");
const message = computed(() => mobileUpdateChecking.value ? "正在读取最新版本…" : mobileUpdateError.value || `当前版本 v${update.value?.current ?? import.meta.env.appVersion}`);
const meta = computed(() => {
  const size = update.value?.size ? `${(update.value.size / 1024 / 1024).toFixed(1)} MB` : "";
  const date = update.value?.uploaded ? new Date(update.value.uploaded) : undefined;
  return [size, date && Number.isFinite(date.getTime()) ? `${date.getMonth() + 1} 月 ${date.getDate()} 日发布` : ""].filter(Boolean).join(" · ");
});

function retry() {
  void checkMobileUpdate().catch(() => {});
}
</script>

<style lang="scss">
.modalDialogPanel.mobileUpdateDialog {
  .versionComparison {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace12);

    .versionItem {
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: var(--uiSpace4);
      min-width: 0;
      > span:first-child { color: var(--uiTextTertiary); font-size: var(--uiFontLabel); }
      strong { overflow-wrap: anywhere; }
    }

    .versionArrow { flex-shrink: 0; color: var(--uiTextTertiary); }
  }

  .updateMeta {
    margin: var(--uiSpace12) 0 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    text-align: center;
  }

  .releaseNotes {
    max-height: min(320px, calc(var(--appHeight, 100vh) * 0.4));
    margin-top: var(--uiSpace16);
    padding: var(--uiSpace12) var(--uiSpace16);
    overflow-y: auto;
    overscroll-behavior: contain;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    &:focus-visible { outline: none; background: var(--uiFillDefault); }
    .emptyNotes { margin: 0; color: var(--uiTextTertiary); font-size: var(--uiFontBody); text-align: center; }
  }
}
</style>
