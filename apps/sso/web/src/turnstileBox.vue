<template>
  <div ref="container" class="verificationBox"></div>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";

const props = defineProps<{ siteKey: string }>();
const emit = defineEmits<{ token: [value: string]; failure: [message: string] }>();
const container = ref<HTMLElement>();
type Turnstile = { render: (node: HTMLElement, options: Record<string, unknown>) => string; remove: (id: string) => void };
let widget: string | undefined;
let api: Turnstile | undefined;
let disposed = false;

onMounted(async () => {
  try {
    await new Promise<void>((resolve, reject) => {
      if ((window as Window & { turnstile?: Turnstile }).turnstile) return resolve();
      const script = document.createElement("script");
      script.src = "https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit";
      script.async = true;
      script.onload = () => resolve();
      script.onerror = () => reject(new Error("安全验证加载失败，请刷新页面"));
      document.head.append(script);
    });
    if (disposed) return;
    api = (window as Window & { turnstile?: Turnstile }).turnstile;
    if (!api || !container.value) throw new Error("安全验证不可用，请刷新页面");
    widget = api.render(container.value, {
      sitekey: props.siteKey,
      callback: (token: string) => emit("token", token),
      "expired-callback": () => emit("token", ""),
      "error-callback": () => {
        emit("token", "");
        emit("failure", "安全验证未完成，请重试");
      },
    });
  } catch (error) {
    if (!disposed) emit("failure", error instanceof Error ? error.message : "安全验证不可用");
  }
});

onBeforeUnmount(() => {
  disposed = true;
  emit("token", "");
  if (widget) api?.remove(widget);
});
</script>

<style lang="scss" scoped>
.verificationBox {
  min-height: 65px;
  max-width: 100%;
  overflow-x: auto;
}
</style>
