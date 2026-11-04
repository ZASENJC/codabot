<template>
  <aside class="noticeBox" role="status">
    <strong>上次提交结果待确认</strong><p class="requestId">请求标识：{{ requestId }}</p>
    <div class="buttonRow"><button type="button" :disabled="busy" @click="emit('lookup')">查询原请求</button><button type="button" :disabled="busy" @click="emit('confirm')">按原标识确认提交</button></div>
  </aside>
</template>

<script setup lang="ts">
defineProps<{ requestId: string; busy: boolean }>();
const emit = defineEmits<{ lookup: []; confirm: [] }>();
</script>
