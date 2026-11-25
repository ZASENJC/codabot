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
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import axios from "axios";
import { saveSettings, settings } from "@/stores/settings";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";

const headers = { "x-coda-desktop": "1", "x-coda-workspace": "1" };
const available = ref<boolean>();
const error = ref("");
const saving = ref(false);
const busy = saving;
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
</script>

<style scoped lang="scss">
.kernelError { color: var(--uiDangerText); }
</style>
