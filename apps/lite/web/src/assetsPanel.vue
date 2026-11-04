<template>
  <section class="panel">
    <header class="panelHeader"><div><h2>项目素材</h2><p v-if="usage">已使用 {{ formatSize(usage.usedBytes) }} / {{ formatSize(usage.quotaBytes) }}</p></div><button :disabled="busy" @click="load">刷新素材</button></header>
    <p v-if="locked" class="readOnlyNote" role="status">桌面来源工程线上只读，不能上传或删除素材。</p>
    <form v-else class="uploadBar" @submit.prevent="save"><label>上传图片、视频或音频<input :key="inputVersion" type="file" accept="image/*,video/*,audio/*" required :disabled="busy" @change="pickFile" /></label><button class="primaryButton" :disabled="busy || !file">{{ busy ? '处理中…' : '上传素材' }}</button></form>
    <ul class="assetGrid">
      <li v-for="asset in assets" :key="asset.id" class="assetCard">
        <img v-if="asset.mimeType.startsWith('image/')" :src="assetUrl(projectId, asset.id)" :alt="asset.name" loading="lazy" />
        <video v-else-if="asset.mimeType.startsWith('video/')" :src="assetUrl(projectId, asset.id)" controls preload="none"></video>
        <audio v-else :src="assetUrl(projectId, asset.id)" controls preload="none"></audio>
        <strong>{{ asset.name }}</strong><span class="mutedText">{{ formatSize(asset.size) }}</span>
        <div class="buttonRow"><a :href="assetUrl(projectId, asset.id, true)" download>下载</a><button v-if="!locked" :disabled="busy" @click="remove(asset)">删除</button></div>
      </li>
    </ul>
    <div class="pagination"><button :disabled="busy || offset === 0" @click="offset -= 24; load()">上一页</button><span>第 {{ offset / 24 + 1 }} 页</span><button :disabled="busy || assets.length < 24" @click="offset += 24; load()">下一页</button></div>
  </section>
</template>

<script setup lang="ts">
import { onMounted, ref } from "vue";
import { assetUrl, formatSize, message, request, upload, type Asset } from "./api";
const props = defineProps<{ projectId: string; locked?: boolean }>();
const emit = defineEmits<{ failure: [message: string] }>();
const assets = ref<Asset[]>([]);
const usage = ref<{ usedBytes: number; quotaBytes: number }>();
const offset = ref(0);
const busy = ref(false);
const file = ref<File>();
const inputVersion = ref(0);
// 同一份选择的重试沿用同一个上传标识：重复点击或网络重试不会重复占用配额。
let clientRef = "";
function pickFile(event: Event) {
  file.value = (event.target as HTMLInputElement).files?.[0];
  clientRef = file.value ? crypto.randomUUID() : "";
}
async function perform(action: () => Promise<void>) {
  if (busy.value) return;
  busy.value = true;
  try { await action(); } catch (cause) { emit("failure", message(cause)); }
  finally { busy.value = false; }
}
async function read() {
  const result = await request<{ entries: Asset[]; usedBytes: number; quotaBytes: number }>(`assets/list?projectId=${props.projectId}&limit=24&offset=${offset.value}`);
  assets.value = result.entries; usage.value = result;
}
function load() { return perform(read); }
function save() { return perform(async () => {
  if (!file.value) return;
  if (!clientRef) clientRef = crypto.randomUUID();
  await upload(props.projectId, file.value, clientRef);
  file.value = undefined; clientRef = ""; inputVersion.value++; offset.value = 0; await read();
}); }
function remove(asset: Asset) {
  if (!window.confirm(`删除素材「${asset.name}」？`)) return;
  return perform(async () => { await request("assets/remove", { method: "DELETE", body: { projectId: props.projectId, id: asset.id } }); await read(); });
}
onMounted(load);
</script>
