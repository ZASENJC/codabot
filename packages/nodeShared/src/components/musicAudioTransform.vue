<template><musicAudioWorkbench ref="workbench" tool="transform" :files="files" @output="emit('output', $event)" @closeError="emit('closeError', $event)" /></template>
<script setup lang="ts">
import { ref } from "vue";
import musicAudioWorkbench from "./musicAudioWorkbench.vue";
import type { MusicAudioFile } from "@coda/music-audio";
defineProps<{ files?: File[] }>();
const emit = defineEmits<{ output: [file: MusicAudioFile]; closeError: [cause: unknown] }>();
const workbench = ref<InstanceType<typeof musicAudioWorkbench>>();
defineExpose({ dispose: async () => { await workbench.value?.dispose(); } });
</script>
