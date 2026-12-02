<template>
  <modalDialog v-model="visible" class="workDialog" width="460px" alignCenter :closeOnClickModal="false" :closeOnPressEscape="!saving" :showClose="!saving" @closed="emit('closed')">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="brand"><icon-link aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">连接远程 Agent</span>
    </template>
    <form @submit.prevent="connect">
      <formField label="标识"><textInput v-model="name" :disabled="saving" placeholder="例如 storyAgent" autocomplete="off" :maxlength="96" /></formField>
      <formField label="Agent Card URL"><textInput v-model="cardUrl" :disabled="saving" placeholder="https://example.com/.well-known/agent-card.json" autocomplete="off" /></formField>
      <formField label="访问令牌（可选）"><textInput v-model="token" type="password" showPassword :disabled="saving" autocomplete="off" /></formField>
      <inlineAlert v-if="error" :title="error" type="error" showIcon />
    </form>
    <template #footer>
      <actionButton variant="secondary" size="medium" compactTouch :disabled="saving" @click="visible = false">取消</actionButton>
      <actionButton variant="ink" size="medium" compactTouch :loading="saving" :disabled="!name.trim() || !cardUrl.trim()" @click="connect">连接</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import axios from "axios";
import { ref } from "vue";
import { toast } from "@/components/ui/toast";
import { IconLink } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import formField from "@/components/ui/formField.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import textInput from "@/components/ui/textInput.vue";

const emit = defineEmits<{ saved: []; closed: [] }>();
const visible = ref(true);
const name = ref("");
const cardUrl = ref("");
const token = ref("");
const saving = ref(false);
const error = ref("");

async function connect() {
  if (saving.value) return;
  error.value = "";
  if (!/^[a-z][a-zA-Z0-9]{0,95}$/.test(name.value.trim())) {
    error.value = "标识须以小写字母开头，仅包含字母和数字";
    return;
  }
  if (!URL.canParse(cardUrl.value.trim()) || !["http:", "https:"].includes(new URL(cardUrl.value.trim()).protocol)) {
    error.value = "请输入有效的 HTTP 或 HTTPS Agent Card 地址";
    return;
  }
  saving.value = true;
  try {
    const { data } = await axios.post("/api/agents/connect", {
      name: name.value.trim(), cardUrl: cardUrl.value.trim(), ...(token.value.trim() ? { token: token.value.trim() } : {}),
    }, { headers: { "x-coda-workspace": "1" } });
    if (data.code !== 200) throw new Error(data.message || "连接失败");
    emit("saved");
    toast.success("远程 Agent 已连接");
    visible.value = false;
  } catch (cause) {
    error.value = axios.isAxiosError(cause) ? cause.response?.data?.message || cause.message : cause instanceof Error ? cause.message : "连接失败";
  } finally { saving.value = false; }
}
</script>
