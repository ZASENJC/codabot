<template>
  <modalDialog v-model="visible" class="workDialog" width="600px" alignCenter :closeOnClickModal="false" :closeOnPressEscape="!saving" :showClose="!saving">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="info"><icon-code aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">Agent 系统提示词</span>
    </template>
    <div v-if="loading" class="loadState" role="status">正在读取系统提示词…</div>
    <div v-else-if="loadError" class="loadState">
      <inlineAlert :title="loadError" type="error" showIcon />
      <actionButton variant="secondary" size="medium" compactTouch @click="loadPrompt">重试</actionButton>
    </div>
    <div v-else class="promptEditor">
      <div class="promptDescription">
        <p>保存后下一条消息生效，留空使用默认提示词。</p>
        <p v-pre>保留 {{tools}}、{{guidelines}}、{{environment}} 及相关条件块，以自动填入工具规则和运行环境。</p>
      </div>
      <textInput v-model="draft" class="promptInput" type="textarea" :rows="14" :maxlength="maxLength" showWordLimit resize="none" :disabled="saving" aria-label="Agent 系统提示词" />
      <inlineAlert v-if="saveError" :title="saveError" type="error" showIcon />
    </div>
    <template #footer>
      <div class="workDialogFooterStart">
        <actionButton variant="secondary" size="medium" compactTouch :disabled="loading || !!loadError || saving" @click="draft = defaultSystemPrompt">恢复默认</actionButton>
      </div>
      <actionButton variant="secondary" size="medium" compactTouch :disabled="saving" @click="visible = false">取消</actionButton>
      <actionButton variant="ink" size="medium" compactTouch :loading="saving" :disabled="loading || !!loadError || !maxLength || draft.length > maxLength" @click="save">保存</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import axios from "axios";
import { onBeforeUnmount, onMounted, ref } from "vue";
import { IconCode } from "@tabler/icons-vue";
import { saveSettings, settings } from "@/stores/settings";
import actionButton from "@/components/ui/actionButton.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import textInput from "@/components/ui/textInput.vue";
import { toast } from "@/components/ui/toast";

const visible = defineModel<boolean>({ default: false });
const draft = ref("");
const defaultSystemPrompt = ref("");
const maxLength = ref(0);
const loading = ref(false);
const saving = ref(false);
const loadError = ref("");
const saveError = ref("");
const controller = new AbortController();
onBeforeUnmount(() => controller.abort());
onMounted(loadPrompt);

async function loadPrompt() {
  if (loading.value) return;
  loading.value = true;
  loadError.value = "";
  try {
    const { data } = await axios.get<{ code: number; data: { defaultSystemPrompt: string; maxLength: number }; message?: string }>("/api/settings/systemPrompt", {
      headers: { "x-coda-workspace": "1", "Cache-Control": "no-cache" }, signal: controller.signal,
    });
    if (data.code !== 200) throw new Error(data.message || "读取系统提示词失败");
    if (typeof data.data?.defaultSystemPrompt !== "string" || !Number.isSafeInteger(data.data.maxLength) || data.data.maxLength <= 0) {
      throw new Error("系统提示词格式错误");
    }
    defaultSystemPrompt.value = data.data.defaultSystemPrompt;
    maxLength.value = data.data.maxLength;
    const saved = settings.value.agentSystemPrompt;
    draft.value = typeof saved === "string" && saved.trim() ? saved : defaultSystemPrompt.value;
  } catch (error) {
    loadError.value = axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message || "读取系统提示词失败，请重试" : error instanceof Error ? error.message : "读取系统提示词失败，请重试";
  } finally { loading.value = false; }
}

async function save() {
  if (saving.value || loading.value || loadError.value || !maxLength.value || draft.value.length > maxLength.value) return;
  const agentSystemPrompt = !draft.value.trim() || draft.value === defaultSystemPrompt.value ? "" : draft.value;
  saving.value = true;
  saveError.value = "";
  try {
    await saveSettings(() => ({ agentSystemPrompt }));
    toast.success("系统提示词已保存");
    visible.value = false;
  } catch (error) {
    saveError.value = axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message || "保存失败，请重试；当前内容已保留" : error instanceof Error ? error.message : "保存失败，请重试；当前内容已保留";
  } finally { saving.value = false; }
}
</script>

<style lang="scss" scoped>
.errorText {
  margin: 0;
  color: var(--uiDangerText);
  font-size: var(--uiFontBody);
  line-height: var(--uiLineBody);
}

.loadState {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace12);
  min-height: 120px;
}

.promptEditor {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-height: 0;

  .promptDescription {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    p { margin: 0; }
  }
}
</style>
