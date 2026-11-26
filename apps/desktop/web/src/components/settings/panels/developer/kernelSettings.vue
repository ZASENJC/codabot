<template>
  <div class="settingRow">
    <div class="settingRowText">
      <div class="settingRowTitle">对话内核</div>
      <div class="settingRowDesc" role="status">{{ description }}</div>
      <div v-if="error" class="settingRowDesc kernelError" role="alert">{{ error }}</div>
    </div>
  </div>
  <div v-if="status?.available" class="settingRow">
    <div class="settingRowText">
      <div class="settingRowTitle">转换旧会话</div>
      <div class="settingRowDesc">将本机已知项目和 Coda 的 pi 会话转为 Coda v2，并保留原文件。</div>
      <div v-if="results" class="settingRowDesc" role="status">已转换 {{ converted }} 个，已是 v2 的有 {{ current }} 个，跳过 {{ skipped.length }} 个。</div>
      <ul v-if="skipped.length" class="kernelResults" aria-label="跳过的会话">
        <li v-for="item in skipped" :key="`${item.workspace}/${item.file}`">{{ item.workspace }} · {{ item.file }} — {{ item.reason || item.status }}</li>
      </ul>
    </div>
    <div class="settingRowControl">
      <actionButton variant="secondary" size="medium" compactTouch :loading="converting" :disabled="converting" @click="convert">一键转换</actionButton>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import axios from "axios";
import actionButton from "@/components/ui/actionButton.vue";

type Conversion = { workspace: string; file: string; status: "converted" | "current" | "readonly" | "conflict" | "failed"; reason?: string };
type KernelStatus = { available: boolean; reason?: string };
const headers = { "x-coda-desktop": "1", "x-coda-workspace": "1" };
const status = ref<KernelStatus>();
const error = ref("");
const converting = ref(false);
const results = ref<Conversion[]>();
const converted = computed(() => results.value?.filter(item => item.status === "converted").length ?? 0);
const current = computed(() => results.value?.filter(item => item.status === "current").length ?? 0);
const skipped = computed(() => results.value?.filter(item => item.status !== "converted" && item.status !== "current") ?? []);
const description = computed(() => status.value ? (status.value.available ? "Coda CLI" : status.value.reason || "对话内核不可用。")
  : error.value ? "无法读取内核状态。" : "正在读取内核状态…");
function message(cause: unknown, fallback: string) {
  return axios.isAxiosError<{message?: string}>(cause) ? cause.response?.data?.message || fallback : cause instanceof Error ? cause.message : fallback;
}
onMounted(async () => {
  try {
    const { data } = await axios.get<{data: KernelStatus}>("/api/settings/kernelStatus", {headers});
    status.value = data.data;
  } catch (cause) { error.value = message(cause, "读取内核状态失败"); }
});
async function convert() {
  if (converting.value || !status.value?.available) return;
  converting.value = true;
  error.value = "";
  results.value = undefined;
  try {
    const { data } = await axios.post<{data: {items: Conversion[]}}>("/api/desktop/convertHistories", {}, {headers});
    results.value = data.data.items;
  } catch (cause) { error.value = message(cause, "转换旧会话失败"); }
  finally { converting.value = false; }
}
</script>

<style scoped lang="scss">
.kernelError { color: var(--uiDangerText); }
.kernelResults { padding-inline-start: 1.25em; overflow-wrap: anywhere; }
</style>
