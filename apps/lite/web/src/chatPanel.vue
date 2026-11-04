<template>
  <section class="panel chatPanel">
    <header class="panelHeader"><h2>文本对话</h2><button :disabled="loading" @click="load">刷新对话</button></header>
    <p v-if="error" class="errorBox" role="alert">{{ error }}</p>
    <pendingPanel v-if="pending" :requestId="pending.requestId" :busy="busy" @lookup="lookup" @confirm="confirm" />
    <div class="pagination"><button :disabled="loading || turns.length < 20" @click="offset += 20; load()">更早记录</button><button :disabled="loading || offset === 0" @click="offset = Math.max(0, offset - 20); load()">较新记录</button></div>
    <ol class="recordList chatHistory" aria-label="对话记录" aria-live="polite">
      <li v-for="turn in turns.toReversed()" :key="turn.id" class="chatTurn">
        <article class="userMessage"><strong>你</strong><p>{{ turn.prompt }}</p></article>
        <article class="assistantMessage"><div class="panelHeader"><strong>{{ turn.modelId }}</strong><span class="stateBadge" :data-state="turn.state">{{ stateLabels[turn.state] }}</span></div><p v-if="turn.reply">{{ turn.reply }}</p><p v-if="turn.message" class="errorText">{{ turn.message }}</p><small class="requestId">{{ turn.requestId }}</small></article>
      </li>
    </ol>
    <form class="composer" @submit.prevent="send">
      <label>文本模型<select v-model="modelId" required :disabled="busy || !enabled || locked"><option v-for="model in models" :key="model.modelId" :value="model.modelId">{{ model.label }}</option></select></label>
      <label>消息<textarea v-model="prompt" required maxlength="32000" rows="4" :disabled="busy || !enabled || locked"></textarea></label>
      <div class="panelHeader"><span v-if="locked" class="mutedText">桌面来源工程线上只读</span><span v-else-if="!enabled" class="mutedText">文本对话尚未开放</span><button class="primaryButton" :disabled="busy || storageFailed || !!pending || !enabled || locked || !modelId || turns.some(turn => turn.state === 'running')">{{ busy ? '提交中…' : '发送消息' }}</button></div>
    </form>
  </section>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";
import { message, request, stateLabels, type ChatTurn } from "./api";
import useSubmission from "./useSubmission";
import pendingPanel from "./pendingPanel.vue";
const props = defineProps<{ userId: string; projectId: string; enabled: boolean; locked?: boolean }>();
const emit = defineEmits<{ failure: [message: string] }>();
const models = ref<{ modelId: string; label: string }[]>([]);
const modelId = ref("");
const prompt = ref("");
const turns = ref<ChatTurn[]>([]);
const loading = ref(false);
const offset = ref(0);
const controller = new AbortController();
let timer: ReturnType<typeof setTimeout>;
const { pending, error, busy, storageFailed, submit, confirm, lookup } = useSubmission(props.userId, props.projectId, "chat", () => { prompt.value = ""; offset.value = 0; void load(); });
async function load() {
  if (loading.value || controller.signal.aborted) return;
  loading.value = true; clearTimeout(timer);
  try { turns.value = await request<ChatTurn[]>(`chat/list?projectId=${props.projectId}&limit=20&offset=${offset.value}`, { signal: controller.signal }); }
  catch (cause) { if (!controller.signal.aborted) emit("failure", message(cause)); }
  finally { loading.value = false; if (!controller.signal.aborted) timer = setTimeout(load, 5000); }
}
function send() { return submit({ modelId: modelId.value, prompt: prompt.value.trim() }); }
onMounted(async () => {
  try { models.value = await request("chat/models", { signal: controller.signal }); modelId.value = models.value[0]?.modelId ?? ""; await load(); }
  catch (cause) { if (!controller.signal.aborted) emit("failure", message(cause)); }
});
onBeforeUnmount(() => { controller.abort(); clearTimeout(timer); });
</script>
