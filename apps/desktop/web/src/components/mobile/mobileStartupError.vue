<template>
  <main class="mobileStartupError" :aria-busy="busy">
    <section class="errorCard" aria-labelledby="mobileStartupErrorTitle">
      <span class="errorBadge" :data-tone="busy ? 'brand' : 'danger'" aria-hidden="true">
        <spinnerIcon v-if="busy" class="spinning" :size="24" />
        <icon-alert-triangle v-else />
      </span>
      <h1 id="mobileStartupErrorTitle">{{ title }}</h1>
      <p class="errorMessage" role="alert">{{ message }}</p>
      <p v-if="hint" class="errorHint">{{ hint }}</p>
      <details v-if="logs" class="errorLogs">
        <summary>查看错误日志</summary>
        <pre tabindex="0" aria-label="错误日志">{{ logs }}</pre>
        <actionButton compactTouch @click="copyLogs">{{ copied ? "已复制" : "复制日志" }}</actionButton>
      </details>
      <p v-if="actionError" class="actionError" role="alert">{{ actionError }}</p>
      <div v-if="!busy" class="errorActions">
        <actionButton variant="ink" size="medium" compactTouch @click="emit('retry')">重试</actionButton>
        <actionButton v-if="remote" variant="secondary" size="medium" compactTouch @click="emit('disconnect')">断开并独立运行</actionButton>
        <actionButton v-if="reinstall" variant="secondary" size="medium" compactTouch :href="downloadUrl" target="_blank" rel="noopener noreferrer">下载最新版</actionButton>
      </div>
    </section>
  </main>
</template>

<script setup lang="ts">
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import { ref } from "vue";
import { IconAlertTriangle } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import { writeClipboardText } from "@/lib/clipboard";

const props = defineProps<{
  title: string;
  message: string;
  hint?: string;
  logs?: string;
  busy?: boolean;
  remote?: boolean;
  reinstall?: boolean;
  actionError?: string;
}>();
const emit = defineEmits<{ retry: []; disconnect: [] }>();

// ACT: 与桌面「下载桌面版」入口一致使用官网下载区，换域名时同步修改。
const downloadUrl = "https://codabot.app/#download";
const copied = ref(false);

async function copyLogs() {
  try {
    await writeClipboardText(props.logs ?? "");
    copied.value = true;
    setTimeout(() => { copied.value = false; }, 1600);
  } catch (error) {
    console.error("复制错误日志失败：", error);
  }
}
</script>

<style lang="scss">
.mobileStartupError {
  display: flex;
  flex-direction: column;
  height: var(--appHeight, 100vh);
  overflow-y: auto;
  overscroll-behavior: contain;
  padding: calc(env(safe-area-inset-top) + var(--uiSpace24)) var(--uiSpace20) calc(env(safe-area-inset-bottom) + var(--uiSpace24));
  background: var(--uiBgCanvas);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontSans);

  .errorCard {
    display: flex;
    flex-direction: column;
    align-items: center;
    width: 100%;
    max-width: 420px;
    margin: auto;
    text-align: center;
  }

  .errorBadge {
    display: grid;
    place-items: center;
    width: 56px;
    height: 56px;
    margin-bottom: var(--uiSpace16);
    border-radius: var(--uiRadiusFull);
    font-size: 28px;

    &[data-tone="danger"] { background: var(--uiDangerTint); color: var(--uiDangerIcon); }
    &[data-tone="brand"] { background: var(--uiBrandTint); color: var(--uiBrandText); }
    svg { width: 28px; height: 28px; }
    .spinning { animation: mobileStartupSpin 0.9s linear infinite; }
  }

  h1 {
    margin: 0 0 var(--uiSpace8);
    font-size: var(--uiFontHeading);
    font-weight: 600;
  }

  .errorMessage {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBody);
    line-height: 1.6;
    overflow-wrap: anywhere;
  }

  .errorHint {
    margin: var(--uiSpace16) 0 0;
    padding: var(--uiSpace12) var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
    font-size: var(--uiFontBodySm);
    line-height: 1.6;
    text-align: left;
  }

  .errorLogs {
    width: 100%;
    margin-top: var(--uiSpace16);
    text-align: left;

    summary {
      padding: var(--uiSpace8) var(--uiSpace6);
      margin-inline: calc(var(--uiSpace6) * -1);
      border-radius: var(--uiRadiusSm);
      color: var(--uiTextTertiary);
      font-size: var(--uiFontLabel);
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);
      &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
    }

    pre {
      max-height: min(280px, calc(var(--appHeight, 100vh) * 0.36));
      margin: 0 0 var(--uiSpace8);
      padding: var(--uiSpace12);
      overflow: auto;
      overscroll-behavior: contain;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontCaption);
      line-height: 1.5;
      white-space: pre-wrap;
      word-break: break-all;
      &:focus-visible { outline: none; background: var(--uiFillDefault); }
    }
  }

  .actionError {
    margin: var(--uiSpace12) 0 0;
    color: var(--uiDangerText);
    font-size: var(--uiFontBodySm);
  }

  .errorActions {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    width: 100%;
    margin-top: var(--uiSpace24);

    .actionButton.actionButton {
      width: 100%;
      height: 44px;
      font-size: var(--uiFontBody);
      line-height: var(--uiLineBody);
    }
  }
}

@keyframes mobileStartupSpin { to { transform: rotate(360deg); } }

@media (prefers-reduced-motion: reduce) {
  .mobileStartupError .errorBadge .spinning { animation: none; }
}
</style>
