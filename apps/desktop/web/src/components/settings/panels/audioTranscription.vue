<template>
  <div class="transcriptionPanel" :aria-busy="loading || saving">
    <div class="settingRow">
      <div class="settingRowText">
        <span class="settingRowTitle">{{ status?.label || '本机转写' }}</span>
        <span v-if="status" class="settingRowDesc">{{ status.supported ? '已配置，可在音频节点点击转文本' : status.reason }}</span>
      </div>
      <div class="settingRowControl">
        <el-button :loading="loading" :disabled="saving" @click="refresh()">刷新状态</el-button>
      </div>
    </div>
    <form class="transcriptionForm" @submit.prevent="save">
      <label for="transcriptionEngine">转写引擎</label>
      <el-select id="transcriptionEngine" v-model="draft.engine" :disabled="!canConfigure || saving" aria-label="转写引擎">
        <el-option value="auto" label="自动（优先系统转写）" />
        <el-option value="native" label="系统转写（macOS）" :disabled="status?.platform !== 'darwin'" />
        <el-option value="whisper" label="Whisper 本机转写" />
      </el-select>
      <label for="whisperExecutable">Whisper 程序绝对路径</label>
      <el-input id="whisperExecutable" v-model="draft.executablePath" :disabled="!canConfigure || saving" :spellcheck="false" />
      <span class="settingRowDesc">留空时查找数据目录中的 asr/bin/whisper-cli 或系统 PATH；Windows 程序名为 whisper-cli.exe。</span>
      <label for="whisperModel">Whisper 模型绝对路径</label>
      <el-input id="whisperModel" v-model="draft.modelPath" :disabled="!canConfigure || saving" :spellcheck="false" />
      <span class="settingRowDesc">留空时使用数据目录中的 asr/ggml-small-q5_1.bin。中文需要多语言模型，不能使用仅英语的 .en 模型。</span>
      <div class="resources">
        <a href="https://github.com/ggml-org/whisper.cpp/releases" target="_blank" rel="noopener noreferrer">获取官方程序</a>
        <a href="https://huggingface.co/ggerganov/whisper.cpp" target="_blank" rel="noopener noreferrer">获取模型</a>
      </div>
      <span v-if="!canConfigure && status" class="settingRowDesc">引擎与模型路径只能在执行设备本机配置。</span>
      <span v-if="error" class="settingRowDesc" role="alert">{{ error }}</span>
      <el-button type="primary" nativeType="submit" :disabled="!canConfigure || loading || !changed" :loading="saving">保存</el-button>
    </form>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import axios from "axios";
import type { AudioTranscriptionConfig, AudioTranscriptionStatus } from "@coda/contracts/desktop";

const headers = { "x-coda-workspace": "1" };
const status = ref<AudioTranscriptionStatus>();
const draft = ref<AudioTranscriptionConfig>({ engine: "auto", executablePath: "", modelPath: "" });
const loading = ref(false);
const saving = ref(false);
const error = ref("");
const lifetime = new AbortController();
const canConfigure = computed(() => status.value?.canConfigure === true);
const changed = computed(() => JSON.stringify(draft.value) !== JSON.stringify(status.value?.config));
onUnmounted(() => lifetime.abort());
onMounted(() => refresh(true));

function message(cause: unknown) {
  return axios.isAxiosError(cause) ? cause.response?.data?.message || cause.message : cause instanceof Error ? cause.message : "音频转写配置操作失败";
}

async function refresh(initial = false) {
  loading.value = true;
  error.value = "";
  try {
    const { data } = await axios.get("/api/workspaces/audio/capabilities", { headers, signal: lifetime.signal });
    if (data.code !== 200) throw new Error(data.message);
    status.value = data.data;
    if (initial && status.value) draft.value = { ...status.value.config };
    window.dispatchEvent(new Event("coda:audio-transcription-updated"));
  } catch (cause) {
    if (!lifetime.signal.aborted) error.value = message(cause);
  } finally { loading.value = false; }
}

async function save() {
  if (saving.value || !canConfigure.value) return;
  saving.value = true;
  error.value = "";
  try {
    await axios.post("/api/audioTranscription/config", { ...draft.value }, { headers, signal: lifetime.signal });
    await refresh();
  } catch (cause) { error.value = message(cause); }
  finally { saving.value = false; }
}
</script>

<style scoped lang="scss">
.transcriptionPanel {
  .transcriptionForm {
    display: grid;
    gap: 12px;
    label { font-weight: 500; }
    .resources { display: flex; gap: 16px; flex-wrap: wrap; }
  }
}
</style>
