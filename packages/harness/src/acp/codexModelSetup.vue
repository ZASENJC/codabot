<template>
  <div class="codexModelSetup" data-quote-skip="1">
    <strong>暂无可用模型</strong>
    <div class="modelActions">
      <actionButton size="small" variant="ink" :loading="loading" @click="emit('login')">使用 ChatGPT 登录</actionButton>
      <actionButton size="small" @click="emit('openSettings', 'account')">登录 Coda 账号</actionButton>
      <actionButton size="small" @click="emit('openSettings', 'providers')">添加供应商</actionButton>
      <actionButton size="small" variant="ghost" @click="emit('recheck')">重新检测</actionButton>
    </div>
  </div>
</template>

<script setup lang="ts">
import { useHost } from "../host";

defineProps<{ loading: boolean }>();
const emit = defineEmits<{ login: []; openSettings: [panel: "account" | "providers"]; recheck: [] }>();
const { components: { actionButton } } = useHost();
</script>

<style scoped lang="scss">
.codexModelSetup {
  text-align: center;
  font-size: var(--uiFontBodySm);

  .modelActions {
    display: flex;
    justify-content: center;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
    margin-top: var(--uiSpace12);
  }
}
</style>
