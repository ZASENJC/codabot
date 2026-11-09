<template>
  <sharedQrCode :value="value" :size="size" :borderless="borderless" />
</template>

<script setup lang="ts">
import sharedQrCode from "@coda/node-shared/qrCode";
defineProps<{ value: string; size?: number; borderless?: boolean }>();
</script>
