<template>
  <form class="transcriptionPanel" :aria-busy="loading || saving" @submit.prevent="save">
    <div class="settingRow">
      <div class="settingRowText">
        <span class="settingRowTitle">{{ status?.label || "本机转写" }}</span>
        <span v-if="status" class="settingRowDesc">{{ status.supported ? "已配置，可在音频节点点击转文本" : status.reason }}</span>
      </div>
      <div class="settingRowControl">
        <actionButton variant="secondary" size="medium" compactTouch :loading="loading" :disabled="saving" @click="refresh()">刷新状态</actionButton>
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <label for="transcriptionEngine" class="settingRowTitle">转写引擎</label>
        <span v-if="!canConfigure && status" class="settingRowDesc">引擎与模型路径只能在执行设备本机配置。</span>
      </div>
      <div class="settingRowControl">
        <selectBox
          id="transcriptionEngine"
          :modelValue="draft.engine"
          class="engineSelect"
          :disabled="!canConfigure || saving"
          aria-label="转写引擎"
          @update:modelValue="value => (draft.engine = value as AudioTranscriptionConfig['engine'])">
          <selectOption value="auto" label="自动（优先系统转写）" />
          <selectOption value="native" label="系统转写（macOS）" :disabled="status?.platform !== 'darwin'" />
          <selectOption value="whisper" label="Whisper 本机转写" />
        </selectBox>
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <label for="whisperExecutable" class="settingRowTitle">Whisper 程序绝对路径</label>
        <span class="settingRowDesc">
          留空时查找数据目录中的 asr/bin/whisper-cli 或系统 PATH；Windows 程序名为 whisper-cli.exe。
          <a class="resourceLink" href="https://github.com/ggml-org/whisper.cpp/releases" target="_blank" rel="noopener noreferrer">获取官方程序</a>
        </span>
      </div>
      <div class="settingRowControl pathControl">
        <textInput id="whisperExecutable" v-model="draft.executablePath" class="pathInput" :disabled="!canConfigure || saving" :spellcheck="false" />
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <label for="whisperModel" class="settingRowTitle">Whisper 模型绝对路径</label>
        <span class="settingRowDesc">
          留空时使用数据目录中的 asr/ggml-small-q5_1.bin。中文需要多语言模型，不能使用仅英语的 .en 模型。
          <a class="resourceLink" href="https://huggingface.co/ggerganov/whisper.cpp" target="_blank" rel="noopener noreferrer">获取模型</a>
        </span>
      </div>
      <div class="settingRowControl pathControl">
        <textInput id="whisperModel" v-model="draft.modelPath" class="pathInput" :disabled="!canConfigure || saving" :spellcheck="false" />
        <actionButton variant="ink" size="medium" compactTouch nativeType="submit" :disabled="!canConfigure || loading || !changed" :loading="saving">保存</actionButton>
      </div>
    </div>

    <inlineAlert v-if="error" :title="error" type="error" showIcon />
  </form>
</template>

<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import axios from "axios";
import type { AudioTranscriptionConfig, AudioTranscriptionStatus } from "@coda/contracts/desktop";
import actionButton from "@/components/ui/actionButton.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import textInput from "@/components/ui/textInput.vue";

const props = withDefaults(defineProps<{ visible?: boolean }>(), { visible: true });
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
watch(() => props.visible, visible => {
  if (visible && status.value && !changed.value && !saving.value) void refresh(true);
});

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
  display: flex;
  flex-direction: column;
  min-width: 0;

  .engineSelect {
    width: min(200px, 100%);
  }

  .pathControl {
    flex: 1 1 240px;

    .pathInput {
      flex: 1 1 180px;
      min-width: 0;
    }
  }

  .resourceLink {
    padding-inline: var(--uiSpace2);
    border-radius: var(--uiRadiusSm);
    color: var(--uiBrandText);
    text-decoration: none;

    &:hover {
      text-decoration: underline;
    }

    &:focus-visible {
      outline: 0;
      background: var(--uiBrandTintStrong);
      text-decoration: underline;
    }
  }

  .inlineAlert {
    margin-top: var(--uiSpace8);
  }
}
</style>
