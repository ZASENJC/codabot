<template>
  <section class="panel">
    <header class="panelHeader"><h2>本机音乐作品</h2><button @click="load">刷新</button></header>
    <div class="fieldGrid"><label>搜索<input v-model="search" type="search" /></label><label>文件夹筛选<input v-model="folder" /></label></div>
    <label>类型<select v-model="kind"><option value="">全部</option><option value="media">音频及分轨</option><option value="text">文本</option></select></label>
    <ul class="recordList"><li v-for="record in filtered" :key="record.key" class="recordCard">
      <p>请求标识：{{ record.requestId }}</p><time>{{ new Date(record.createdAt).toLocaleString() }}</time>
      <label>文件夹<input :value="record.folder" :disabled="readOnly" @change="move(record, ($event.target as HTMLInputElement).value)" /></label>
      <template v-if="record.result.kind === 'text'"><article v-for="(version, index) in record.result.versions" :key="index"><strong>{{ version.title || `版本 ${index + 1}` }}</strong><pre class="musicText">{{ version.text }}</pre></article></template>
      <template v-else><div v-for="asset in record.result.assets" :key="asset.path"><strong>{{ asset.music?.title || asset.music?.stemName || asset.path }}</strong><p v-if="asset.music?.tags">{{ asset.music.tags }}</p><pre v-if="asset.music?.lyrics" class="musicText">{{ asset.music.lyrics }}</pre><audio v-if="asset.mediaType === 'audio' && urls[record.key + asset.path]" controls :src="urls[record.key + asset.path]"></audio><a v-if="urls[record.key + asset.path]" :href="urls[record.key + asset.path]" download>下载</a><button v-if="!readOnly && asset.mediaType === 'audio' && validMetadata(asset)" @click="selectSource(asset)">作为来源复用</button></div></template>
      <button v-if="!readOnly" @click="remove(record)">从作品视图删除</button>
    </li></ul>
  </section>
</template>
<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { listMusic, onMusicChange, updateMusic, type MusicRecord } from "./musicStorage";
import { message, request, sessionSnapshot } from "./api";
import type { GeneratedMusicAsset } from "@coda/media/types";
import type { MusicSource } from "@coda/music";
const props = defineProps<{ userId: string; projectId: string; readOnly?: boolean }>();
const emit = defineEmits<{ failure: [message: string]; source: [source: MusicSource] }>();
const records = ref<MusicRecord[]>([]); const search = ref(""); const folder = ref(""); const kind = ref(""); const urls = ref<Record<string, string>>({});
const filtered = computed(() => records.value.filter(item => (!kind.value || item.result.kind === kind.value) && item.folder.includes(folder.value) && JSON.stringify(item.result).toLowerCase().includes(search.value.toLowerCase())));
let disposed = false; let generation = 0;
function guard() { if (disposed) throw new DOMException("页面已切换", "AbortError"); sessionSnapshot()(); }
function validMetadata(asset: GeneratedMusicAsset) { return typeof asset.music?.upstreamTaskId === "string" && !!asset.music.upstreamTaskId.trim() && Number.isSafeInteger(asset.music.clip) && asset.music.clip! >= 0; }
async function selectSource(asset: GeneratedMusicAsset) {
  if (props.readOnly || !validMetadata(asset)) return;
  const check = sessionSnapshot();
  const taskId = asset.music!.upstreamTaskId!; const clip = asset.music!.clip!;
  try {
    const result = await request<{ works: { taskId: string; clip: number }[] }>(`music/works?${new URLSearchParams({ projectId: props.projectId })}`);
    check(); if (disposed) return;
    if (!Array.isArray(result.works) || !result.works.some(work => work.taskId === taskId && work.clip === clip)) throw new Error("该作品当前不可作为来源");
    emit("source", { kind: "work", taskId, clip });
  } catch (cause) { if (!disposed) emit("failure", message(cause)); }
}
async function load() { const current = ++generation; const check = props.readOnly ? () => {} : sessionSnapshot(); try { const next = await listMusic(props.userId, props.projectId); check(); if (disposed || current !== generation) return; Object.values(urls.value).forEach(URL.revokeObjectURL); const values: Record<string, string> = {}; for (const item of next) for (const [path, blob] of Object.entries(item.blobs)) values[item.key + path] = URL.createObjectURL(blob); urls.value = values; records.value = next; } catch (cause) { if (!disposed && current === generation) emit("failure", message(cause)); } }
async function move(record: MusicRecord, folder: string) { const check = sessionSnapshot(); try { await updateMusic(record, { folder: folder.trim() }, () => { guard(); check(); }); await load(); } catch (cause) { if (!disposed) emit("failure", message(cause)); } }
async function remove(record: MusicRecord) { if (!window.confirm("从本机作品视图删除？")) return; const check = sessionSnapshot(); try { await updateMusic(record, { hidden: true }, () => { guard(); check(); }); await load(); } catch (cause) { if (!disposed) emit("failure", message(cause)); } }
const unsubscribe = onMusicChange(props.userId, props.projectId, load); onMounted(load); onBeforeUnmount(() => { disposed = true; generation++; unsubscribe(); Object.values(urls.value).forEach(URL.revokeObjectURL); });
</script>
<style lang="scss" scoped>
.musicText { white-space: pre-wrap; overflow-wrap: anywhere; }
audio { max-width: 100%; }
</style>
