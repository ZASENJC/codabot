<template>
  <svg
    class="terminalLiveIcon"
    :width="size"
    :height="size"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    stroke-width="2"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true">
    <rect x="3" y="4" width="18" height="16" rx="3" />
    <path d="M7.5 9.5l3 2.5l-3 2.5" />
    <path class="terminalCursor" d="M13.5 15h3.5" />
  </svg>
</template>

<script setup lang="ts">
// 左栏会话行：会话挂着运行中的后台进程时代替时间显示的终端标志，光标逐拍闪烁。
withDefaults(defineProps<{ size?: number }>(), { size: 14 });
</script>

<style lang="scss" scoped>
.terminalLiveIcon {
  display: block;
  flex: none;

  .terminalCursor {
    stroke: var(--uiBrand);
    animation: terminalCursorBlink 1.1s steps(1) infinite;
  }
}

@keyframes terminalCursorBlink {
  50% {
    opacity: 0;
  }
}

@media (prefers-reduced-motion: reduce) {
  .terminalLiveIcon .terminalCursor {
    animation: none;
  }
}
</style>
