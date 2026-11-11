<template>
  <div class="turnstileWrap" :aria-busy="isLoading">
    <p v-if="isLoading && !loadError" class="mutedText" role="status">正在加载人机验证…</p>
    <div v-show="!loadError || isRendered" ref="container" class="verificationBox"></div>
    <div v-if="loadError" class="turnstileError" role="alert">
      <span>{{ loadError }}</span>
      <button type="button" class="retryBtn" @click="mountWidget">重试</button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";
import { ensureTurnstileScript, type Turnstile } from "./turnstile";

const slowHintMs = 20_000;

const props = defineProps<{ siteKey: string; action: "login" | "register" | "resetPassword" }>();
const emit = defineEmits<{ token: [value: string]; failure: [message: string] }>();
const container = ref<HTMLElement>();
const loadError = ref("");
const isLoading = ref(true);
const isRendered = ref(false);
let widget: string | undefined;
let api: Turnstile | undefined;
let disposed = false;
let mountAttempt = 0;
let slowTimer: number | undefined;

function clearSlowTimer() {
  window.clearTimeout(slowTimer);
  slowTimer = undefined;
}

// 出错或较慢时只提示并给出重试，不移除组件：Turnstile 会自行重试，晚到的令牌照常生效，慢网络下不会被反复打断。
function widgetCallbacks(attempt: number) {
  let hasToken = false;
  const isCurrent = () => !disposed && attempt === mountAttempt;
  const stopWaiting = () => {
    clearSlowTimer();
    isLoading.value = false;
  };
  const fail = (message: string) => {
    if (!isCurrent()) return;
    stopWaiting();
    loadError.value = message;
    emit("token", "");
    emit("failure", message);
  };
  const waitForVerification = () => {
    if (!isCurrent()) return;
    clearSlowTimer();
    isLoading.value = true;
    hasToken = false;
    emit("token", "");
    slowTimer = window.setTimeout(() => fail("人机验证响应较慢，可继续等待或点击重试"), slowHintMs);
  };
  return {
    fail,
    waitForVerification,
    options: {
      callback: (token: string) => {
        if (!isCurrent()) return;
        stopWaiting();
        hasToken = true;
        loadError.value = "";
        emit("token", token);
      },
      "expired-callback": waitForVerification,
      "timeout-callback": waitForVerification,
      // 进入交互后由 Turnstile 管理作答时限，不让等待计时打扰用户操作。
      "before-interactive-callback": () => { if (isCurrent()) stopWaiting(); },
      "after-interactive-callback": () => { if (!hasToken) waitForVerification(); },
      "error-callback": (code: string) => fail(`人机验证失败（${code}），请稍候或点击重试`),
      "unsupported-callback": () => fail("当前浏览器不支持人机验证，请使用最新版 Chrome、Edge、Firefox 或 Safari"),
    },
  };
}

async function mountWidget() {
  if (disposed) return;
  const attempt = ++mountAttempt;
  clearSlowTimer();
  loadError.value = "";
  isLoading.value = true;
  emit("token", "");
  if (widget && api) {
    try { api.remove(widget); } catch { /* 忽略已移除实例 */ }
  }
  widget = undefined;
  isRendered.value = false;
  const callbacks = widgetCallbacks(attempt);
  try {
    api = await ensureTurnstileScript();
    if (disposed || attempt !== mountAttempt || !container.value) return;
    container.value.replaceChildren();
    const isDark = document.documentElement.classList.contains("dark") ||
      document.documentElement.dataset.theme === "dark" ||
      (!document.documentElement.dataset.theme && window.matchMedia?.("(prefers-color-scheme: dark)").matches);
    callbacks.waitForVerification();
    widget = api.render(container.value, {
      sitekey: props.siteKey,
      action: props.action,
      theme: isDark ? "dark" : "light",
      ...callbacks.options,
    });
    isRendered.value = true;
  } catch (error) {
    callbacks.fail(error instanceof Error ? error.message : "人机验证不可用");
  }
}

onMounted(() => {
  void mountWidget();
});

onBeforeUnmount(() => {
  disposed = true;
  clearSlowTimer();
  emit("token", "");
  if (widget && api) {
    try { api.remove(widget); } catch { /* 忽略清理异常 */ }
  }
});
</script>

<style lang="scss" scoped>
.turnstileWrap {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  width: 100%;
  min-width: 0;

  .verificationBox {
    display: flex;
    justify-content: center;
    min-height: 65px;
    max-width: 100%;
    overflow-x: auto;
  }

  .turnstileError {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);

    .retryBtn {
      flex-shrink: 0;
      min-height: 32px;
      padding: var(--uiSpace4) var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBgElevated);
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      font-weight: 500;
      cursor: pointer;

      &:hover:not(:disabled) {
        background: var(--uiFillDefault);
      }

      &:focus-visible:not(:disabled) {
        outline: none;
        background: var(--uiBrandTintStrong);
      }
    }
  }
}
</style>
