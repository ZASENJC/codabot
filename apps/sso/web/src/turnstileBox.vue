<template>
  <div class="turnstileWrap">
    <div ref="container" class="verificationBox"></div>
    <div v-if="loadError" class="turnstileError" role="alert">
      <span>{{ loadError }}</span>
      <button type="button" class="retryBtn" @click="mountWidget">重试</button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";

type Turnstile = {
  render: (node: HTMLElement, options: Record<string, unknown>) => string;
  remove: (id: string) => void;
};

let scriptPromise: Promise<Turnstile> | null = null;

function ensureTurnstileScript(): Promise<Turnstile> {
  const win = window as Window & { turnstile?: Turnstile };
  if (win.turnstile) return Promise.resolve(win.turnstile);
  if (scriptPromise) return scriptPromise;
  scriptPromise = new Promise<Turnstile>((resolve, reject) => {
    const existing = document.querySelector<HTMLScriptElement>('script[data-coda-turnstile="1"]');
    if (existing) existing.remove();
    const script = document.createElement("script");
    script.src = "https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit";
    script.async = true;
    script.dataset.codaTurnstile = "1";
    script.onload = () => {
      if (win.turnstile) resolve(win.turnstile);
      else {
        scriptPromise = null;
        reject(new Error("人机验证组件初始化失败"));
      }
    };
    script.onerror = () => {
      scriptPromise = null;
      script.remove();
      reject(new Error("人机验证加载失败，请检查网络后重试"));
    };
    document.head.append(script);
  });
  return scriptPromise;
}

const props = defineProps<{ siteKey: string; action: "login" | "register" | "resetPassword" }>();
const emit = defineEmits<{ token: [value: string]; failure: [message: string] }>();
const container = ref<HTMLElement>();
const loadError = ref("");
let widget: string | undefined;
let api: Turnstile | undefined;
let disposed = false;

async function mountWidget() {
  if (disposed) return;
  loadError.value = "";
  emit("token", "");
  if (widget && api) {
    try { api.remove(widget); } catch { /* 忽略已移除实例 */ }
    widget = undefined;
  }
  try {
    api = await ensureTurnstileScript();
    if (disposed || !container.value) return;
    container.value.innerHTML = "";
    const isDark = document.documentElement.classList.contains("dark") ||
      document.documentElement.dataset.theme === "dark" ||
      (!document.documentElement.dataset.theme && window.matchMedia?.("(prefers-color-scheme: dark)").matches);
    widget = api.render(container.value, {
      sitekey: props.siteKey,
      action: props.action,
      theme: isDark ? "dark" : "light",
      callback: (token: string) => {
        loadError.value = "";
        emit("token", token);
      },
      "expired-callback": () => emit("token", ""),
      "error-callback": () => {
        emit("token", "");
        loadError.value = "人机验证未通过，请点击重试";
        emit("failure", "人机验证未完成，请重试");
      },
    });
  } catch (error) {
    if (disposed) return;
    const message = error instanceof Error ? error.message : "人机验证不可用";
    loadError.value = message;
    emit("failure", message);
  }
}

onMounted(() => {
  void mountWidget();
});

onBeforeUnmount(() => {
  disposed = true;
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
