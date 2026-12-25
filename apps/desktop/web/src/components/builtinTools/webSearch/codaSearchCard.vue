<template>
  <div v-if="view" class="codaSearchCard" role="group" aria-label="改用 Coda 搜索">
    <icon-world-search class="cardIcon" :size="16" aria-hidden="true" />
    <span class="cardText" role="status">
      <strong>{{ switched ? "已改用 Coda 搜索" : "联网搜索失败" }}</strong>
      {{ switched ? "重新提问即可继续。可随时在联网搜索设置里换回。" : hint }}
    </span>
    <actionButton v-if="!switched && view.coda.state === 'available'" variant="ink" :loading="switching" :disabled="switching" @click="change">改用 Coda 搜索</actionButton>
    <actionButton v-else-if="!switched && retryable" :loading="loading" :disabled="loading" @click="load">重试</actionButton>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { IconWorldSearch } from "@tabler/icons-vue";
import type { CodaSearchStatus } from "@coda/contracts/webSearch";
import actionButton from "@/components/ui/actionButton.vue";
import { toast } from "@/components/ui/toast";
import { errorMessage } from "@/components/bot/botState";
import { codaSearchHint, loadCodaSearch, switchToCodaSearch } from "./codaSearch";

// 所选搜索服务失败时显示在回复末尾；已在用 Coda 搜索、当前账号用不了或读不到本机设置时不显示。
const view = ref<{ provider: string; coda: CodaSearchStatus }>();
const loading = ref(false);
const switching = ref(false);
const switched = ref(false);
const hint = computed(() => view.value ? codaSearchHint(view.value.coda) : "");
const retryable = computed(() => view.value?.coda.state !== "available");

async function load() {
  if (loading.value) return;
  loading.value = true;
  try {
    const next = await loadCodaSearch();
    const usable = next.provider !== "coda" && next.coda.state !== "siteAccount" && next.coda.state !== "notConfigured";
    view.value = usable ? next : undefined;
  } catch {
    // 远程访问等场景读不到本机设置，保持原样。
  } finally {
    loading.value = false;
  }
}

async function change() {
  if (switching.value) return;
  switching.value = true;
  try {
    await switchToCodaSearch();
    switched.value = true;
  } catch (error) {
    toast.error(errorMessage(error, "切换失败，请重试"));
  } finally {
    switching.value = false;
  }
}

onMounted(load);
</script>

<style scoped lang="scss">
.codaSearchCard {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;
  margin: var(--uiSpace4) 0 var(--uiSpace8);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  .cardIcon {
    flex-shrink: 0;
    color: var(--uiTextSecondary);
  }

  .cardText {
    flex: 1 1 220px;
    min-width: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);

    strong {
      display: block;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      font-weight: 550;
      line-height: var(--uiLineBodySm);
    }
  }
}
</style>
