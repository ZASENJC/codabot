<template>
  <div class="settingRow">
    <div class="settingRowText">
      <div class="settingRowTitle">对话内核</div>
      <div class="settingRowDesc" role="status">{{ description }}</div>
      <div v-if="error" class="settingRowDesc kernelError" role="alert">{{ error }}</div>
    </div>
    <div class="settingRowControl">
      <selectBox :modelValue="available === false ? 'pi' : selected" aria-label="对话内核" :disabled="!available || busy" @update:modelValue="select">
        <selectOption value="pi" label="pi" />
        <selectOption value="codacli" label="Coda CLI" />
      </selectBox>
    </div>
  </div>
  <div v-if="available" class="settingRow">
    <div class="settingRowText">
      <div class="settingRowTitle">转换旧会话</div>
      <div class="settingRowDesc">将本机已知项目和 Coda 的 pi 会话转为 Coda v2，并保留原文件。</div>
      <div v-if="results" class="settingRowDesc" role="status">已转换 {{ converted }} 个，已是 v2 的有 {{ current }} 个，跳过 {{ skipped.length }} 个。</div>
      <ul v-if="skipped.length" class="kernelResults" aria-label="跳过的会话">
        <li v-for="item in skipped" :key="`${item.workspace}/${item.file}`">{{ item.workspace }} · {{ item.file }} — {{ item.reason || item.status }}</li>
      </ul>
    </div>
    <div class="settingRowControl">
      <actionButton variant="secondary" size="medium" compactTouch :loading="converting" :disabled="busy" @click="convert">一键转换</actionButton>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import axios from "axios";
import { saveSettings, settings } from "@/stores/settings";
import actionButton from "@/components/ui/actionButton.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";

type Conversion = { workspace: string; file: string; status: "converted" | "current" | "readonly" | "conflict" | "failed"; reason?: string };
const headers = { "x-coda-desktop": "1", "x-coda-workspace": "1" };
const available = ref<boolean>();
const error = ref("");
const saving = ref(false);
const converting = ref(false);
const busy = computed(() => saving.value || converting.value);
const results = ref<Conversion[]>();
const converted = computed(() => results.value?.filter(item => item.status === "converted").length ?? 0);
const current = computed(() => results.value?.filter(item => item.status === "current").length ?? 0);
const skipped = computed(() => results.value?.filter(item => item.status !== "converted" && item.status !== "current") ?? []);
const selected = computed(() => (settings.value.agent as { kernel?: string } | undefined)?.kernel === "codacli" ? "codacli" : "pi");
const description = computed(() => available.value === false ? "此环境使用 pi。Coda CLI 需要 Tauri 桌面宿主。"
  : available.value ? "下次对话时使用所选内核。" : error.value ? "无法读取内核状态。" : "正在读取内核状态…");
function message(cause: unknown, fallback: string) {
  return axios.isAxiosError<{message?: string}>(cause) ? cause.response?.data?.message || fallback : cause instanceof Error ? cause.message : fallback;
}
onMounted(async () => {
  try {
    const { data } = await axios.get<{data: {available: boolean}}>("/api/settings/kernelStatus", {headers});
    available.value = data.data.available;
  } catch (cause) { error.value = message(cause, "读取内核状态失败"); }
});
async function select(value: unknown) {
  if (!available.value || busy.value || (value !== "pi" && value !== "codacli")) return;
  saving.value = true;
  error.value = "";
  try {
    await saveSettings(previous => ({agent: {...(previous.agent && typeof previous.agent === "object" ? previous.agent : {}), kernel:value}}));
  } catch (cause) { error.value = message(cause, "保存内核设置失败"); }
  finally { saving.value = false; }
}
async function convert() {
  if (busy.value || !available.value) return;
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
