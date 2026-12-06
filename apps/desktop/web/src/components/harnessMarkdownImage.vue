<template>
  <component :is="COMPONENT_RENDERERS.image" :key="image.node.url" v-bind="image" :node="node" />
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { COMPONENT_RENDERERS, type ImageNodeRendererProps } from "vue-stream-markdown";

// 文档里的图片：先交给 Harness 解析（相对路径从远端读出），解析期间显示加载态，解析不出时保留原地址（显示为加载失败）。
const props = defineProps<{ image: ImageNodeRendererProps; resolve: (src: string) => Promise<string | undefined> }>();

const resolved = ref<string>();
const loading = ref(true);
const node = computed(() => ({ ...props.image.node, url: resolved.value ?? props.image.node.url, loading: loading.value }));

watch(() => props.image.node.url, async url => {
  resolved.value = undefined;
  loading.value = true;
  try {
    const value = await props.resolve(url);
    if (url === props.image.node.url) resolved.value = value;
  } finally {
    if (url === props.image.node.url) loading.value = false;
  }
}, { immediate: true });
</script>
