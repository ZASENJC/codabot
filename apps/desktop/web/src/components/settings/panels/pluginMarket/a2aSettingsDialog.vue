<template>
  <modalDialog v-model="visible" class="workDialog" width="520px" alignCenter :closeOnClickModal="false" :closeOnPressEscape="!saving" :showClose="!saving" @closed="emit('closed')">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="info"><icon-settings aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">A2A 服务</span>
    </template>
    <form class="a2aForm" :aria-busy="loading" @submit.prevent="save">
      <loadingMask :loading="loading" />
      <formField label="允许外部 Agent 调用本地团队"><toggleSwitch v-model="enabled" :disabled="loading || saving" aria-label="开启 A2A 服务" /></formField>
      <formField label="授权工作区">
        <div class="directoryField"><textInput v-model="directory" dir="ltr" placeholder="选择允许团队操作的工作区" :disabled="loading || saving" /><workspacePicker v-model="directory" :disabled="loading || saving" /></div>
      </formField>
      <formField label="文本模型">
        <modelPopover v-model="selectedModel" v-model:reasoningEffort="reasoningEffort" :active="visible" :disabled="loading || saving" />
      </formField>
      <formField v-if="url" label="服务地址"><textInput :modelValue="url" dir="ltr" readonly :disabled="loading || saving" /></formField>
      <formField v-if="token" label="访问令牌">
        <textInput :modelValue="token" type="password" dir="ltr" showPassword readonly :disabled="loading || saving" autocomplete="off" />
      </formField>
      <formField v-else-if="hasToken" label="访问令牌">
        <div class="tokenVaultRow">
          <span class="a2aHint">已保存在系统钥匙串（不回显明文）</span>
          <actionButton variant="secondary" size="compact" compactTouch :loading="rotating" :disabled="loading || saving || !loaded" @click="rotate">重新生成令牌</actionButton>
        </div>
      </formField>
      <p class="a2aHint">{{ token ? "访问令牌仅本次展示，关闭弹窗后不再回显；如需更换请重新生成。" : "外部调用需使用访问令牌，仅可操作已授权的工作区。" }}</p>
      <inlineAlert v-if="error" class="settingsError" :title="error" type="error" showIcon />
    </form>
    <template #footer>
      <actionButton variant="secondary" size="medium" compactTouch :disabled="saving" @click="visible = false">关闭</actionButton>
      <actionButton variant="ink" size="medium" compactTouch :loading="saving" :disabled="loading || !loaded || (enabled && (!directory.trim() || !selectedModel))" @click="save">保存</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import axios from "axios";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { toast } from "@/components/ui/toast";
import { IconSettings } from "@tabler/icons-vue";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import { readNodeModelId } from "@coda/nodes-scaffold/nodeAi";
import modelPopover from "@/components/modelPopover.vue";
import actionButton from "@/components/ui/actionButton.vue";
import formField from "@/components/ui/formField.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import loadingMask from "@/components/ui/loadingMask.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import textInput from "@/components/ui/textInput.vue";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import workspacePicker from "@/components/workspacePicker.vue";
import { modelChoices, resolveModelChoice } from "@/stores/settings";

type A2aSettings = { enabled: boolean; directory: string; token?: string; hasToken?: boolean; url: string; modelId?: string; thinkingLevel?: ThinkingLevel };
const emit = defineEmits<{ saved: []; closed: [] }>();
const visible = ref(true);
const enabled = ref(false);
const directory = ref("");
const selectedModel = ref("");
const thinkingLevel = ref<ThinkingLevel>();
const reasoningEffort = computed({ get: () => thinkingLevel.value ?? "", set: (value: string) => { thinkingLevel.value = value ? value as ThinkingLevel : undefined; } });
const token = ref("");
const hasToken = ref(false);
const url = ref("");
const loading = ref(true);
const loaded = ref(false);
const saving = ref(false);
const rotating = ref(false);
const error = ref("");
const headers = { "x-coda-workspace": "1" };
const controller = new AbortController();
onBeforeUnmount(() => controller.abort());
onMounted(async () => {
  try { await load(); }
  catch (cause) { error.value = errorMessage(cause); }
  finally { loading.value = false; }
});

function errorMessage(cause: unknown) {
  return axios.isAxiosError(cause) ? cause.response?.data?.message || cause.message : cause instanceof Error ? cause.message : "操作失败";
}

async function load() {
  const { data } = await axios.get<{ code: number; data: A2aSettings; message?: string }>("/api/agents/a2a/get", { headers, signal: controller.signal });
  if (data.code !== 200) throw new Error(data.message || "读取 A2A 设置失败");
  applySettings(data.data);
}

function applySettings(value: A2aSettings) {
  if (!value || typeof value.enabled !== "boolean" || typeof value.directory !== "string") throw new Error("A2A 设置格式错误");
  enabled.value = value.enabled;
  directory.value = value.directory;
  selectedModel.value = value.modelId ?? "";
  thinkingLevel.value = value.thinkingLevel;
  token.value = value.token ?? "";
  hasToken.value = Boolean(value.hasToken || value.token);
  url.value = value.url;
  loaded.value = true;
}

async function submit(rotateToken = false) {
  if (saving.value || rotating.value || loading.value || !loaded.value) return;
  if (rotateToken) rotating.value = true;
  else saving.value = true;
  error.value = "";
  try {
    const model = resolveModelChoice(readNodeModelId(selectedModel.value), modelChoices.value);
    if (enabled.value && !model) throw new Error("请选择可用的文本模型");
    const { data } = await axios.put("/api/agents/a2a/save", {
      enabled: enabled.value, directory: directory.value.trim(), modelId: model?.modelId ?? "",
      ...(thinkingLevel.value ? { thinkingLevel: thinkingLevel.value } : {}),
      ...(rotateToken ? { rotateToken: true } : {}),
    }, { headers });
    if (data.code !== 200) throw new Error(data.message || "保存 A2A 设置失败");
    applySettings(data.data);
    emit("saved");
    toast.success(rotateToken ? "A2A 访问令牌已重新生成" : "A2A 设置已保存");
  } catch (cause) { error.value = errorMessage(cause); }
  finally {
    saving.value = false;
    rotating.value = false;
  }
}

function save() {
  return submit(false);
}

function rotate() {
  return submit(true);
}
</script>

<style scoped lang="scss">
.a2aForm {
  position: relative;
}
.directoryField {
  display: flex;
  gap: var(--uiSpace8);
  width: 100%;
  :deep(.workspaceButton) { flex-shrink: 0; max-width: 180px; }
}
.tokenVaultRow {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  width: 100%;
}
.a2aHint {
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}
.settingsError { margin-top: var(--uiSpace12); }
</style>
