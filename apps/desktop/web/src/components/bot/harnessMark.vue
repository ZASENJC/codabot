<template>
  <moduleMark module="harness" :size="size" />
</template>

<script setup lang="ts">
import moduleMark from "@/components/layout/moduleMark.vue";

// Coda Harness 标志：与左侧一级入口同一 Logo，经宿主组件提供给模块页面使用。
const { size = 20 } = defineProps<{ size?: number | string }>();
</script>
