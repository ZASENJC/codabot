<template>
  <section class="panel">
    <header class="panelHeader"><h2>生成任务</h2><button :disabled="busy" @click="load">刷新任务</button></header>
    <ul class="recordList">
      <li v-for="task in tasks" :key="task.id" class="recordCard">
        <div class="panelHeader"><strong>{{ typeLabels[task.mediaType] }}生成</strong><span class="stateBadge" :data-state="task.state">{{ stateLabels[task.state] }}</span></div>
        <time>{{ new Date(task.createdAt).toLocaleString() }}</time><p class="requestId">请求标识：{{ task.requestId }}</p>
        <p v-if="task.result && task.result.code !== 200" class="errorText">{{ task.result.message }}</p>
        <div v-if="task.result?.code === 200" class="buttonRow"><a v-for="(asset, index) in resultAssets(task)" :key="asset.path" :href="assetUrl(projectId, asset.path, true)" download>下载结果 {{ index + 1 }}<template v-if="'music' in asset && asset.music"> · {{ asset.music.title || asset.music.stemName }}</template></a></div>
        <template v-if="task.result?.data && !Array.isArray(task.result.data) && task.result.data.kind === 'text'"><article v-for="(version, index) in task.result.data.versions" :key="index"><strong>{{ version.title || `版本 ${index + 1}` }}</strong><pre class="musicText">{{ version.text }}</pre></article></template>
        <button v-if="task.result?.code === 200 && task.result.data && !Array.isArray(task.result.data)" :disabled="busy" @click="save(task)">保存到本机作品</button>
        <button v-if="!locked && (task.state === 'unknown' || task.state === 'failed')" :disabled="busy" @click="recover(task)">恢复原任务</button>
        <button v-if="!locked && (task.state === 'queued' || task.state === 'running')" :disabled="busy" @click="cancel(task)">取消任务</button>
      </li>
    </ul>
    <div class="pagination"><button :disabled="busy || offset === 0" @click="offset -= 20; load()">上一页</button><span>第 {{ offset / 20 + 1 }} 页</span><button :disabled="busy || tasks.length < 20" @click="offset += 20; load()">下一页</button></div>
  </section>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";
import { assetUrl, downloadAsset, mediaTransport, musicClient, message, request, sessionSnapshot, stateLabels, type Task } from "./api";
import { saveMusic } from "./musicStorage";
import type { GeneratedMusicAsset } from "@coda/media/types";
const props = defineProps<{ userId: string; projectId: string; locked?: boolean }>();
const emit = defineEmits<{ failure: [message: string] }>();
const typeLabels = { image: "图片", video: "视频", audio: "音频" };
const tasks = ref<Task[]>([]);
const offset = ref(0);
const busy = ref(false);
const controller = new AbortController();
let timer: ReturnType<typeof setTimeout>;
function resultAssets(task: Task): GeneratedMusicAsset[] {
  const data = task.result?.data;
  return Array.isArray(data) ? data : data?.kind === "media" ? data.assets : [];
}
async function save(task: Task) {
  const result = task.result?.data;
  if (!result || Array.isArray(result) || busy.value) return;
  busy.value = true;
  const checkSession = sessionSnapshot();
  const guard = () => { controller.signal.throwIfAborted(); checkSession(); };
  try { await saveMusic(props.userId, props.projectId, task.requestId, task.createdAt, result, asset => downloadAsset(props.projectId, asset.path), guard); }
  catch (cause) { if (!controller.signal.aborted) emit("failure", message(cause)); }
  finally { busy.value = false; }
}
async function recover(task: Task) {
  if (busy.value) return;
  busy.value = true;
  try { await musicClient.recover(props.projectId, task.requestId); }
  catch (cause) { emit("failure", message(cause)); }
  finally { busy.value = false; await load(); }
}
async function load() {
  if (busy.value || controller.signal.aborted) return;
  busy.value = true; clearTimeout(timer);
  try { tasks.value = await request<Task[]>(`tasks/list?projectId=${props.projectId}&limit=20&offset=${offset.value}`, { signal: controller.signal }); }
  catch (cause) { if (!controller.signal.aborted) emit("failure", message(cause)); }
  finally { busy.value = false; if (!controller.signal.aborted) timer = setTimeout(load, 5000); }
}
async function cancel(task: Task) {
  if (busy.value) return;
  if (task.state === "running" && !window.confirm("任务已经开始。取消后结果可能仍需确认，不能保证撤销费用。继续取消？")) return;
  busy.value = true;
  try { await mediaTransport.cancel(props.projectId, [task.requestId], AbortSignal.timeout(10000)); }
  catch (cause) { emit("failure", message(cause)); }
  finally { busy.value = false; await load(); }
}
onMounted(load);
onBeforeUnmount(() => { controller.abort(); clearTimeout(timer); });
</script>
