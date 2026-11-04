<template>
  <section class="panel">
    <h2>音乐创作</h2>
    <p v-if="error" role="alert" class="errorBox">{{ error }}</p>
    <p v-if="draftBlocked" role="alert">草稿恢复失败，原存档已保留，自动保存暂停。<button type="button" @click="restoreDraft">重试恢复</button><button type="button" @click="resetDraft">重置草稿</button></p>
    <p v-if="pending" role="status">上次请求 {{ pending }} 的提交结果待确认。请在任务列表查找原任务，切勿重复提交。<button @click="lookup">查询原任务</button></p>
    <form class="generationForm" @submit.prevent="submit">
      <fieldset :disabled="busy || locked || !enabled || !!pending">
        <label>操作<select v-model="op"><option v-for="item in musicOperations" :key="item.op" :value="item.op">{{ item.label }}</option></select></label>
        <p>{{ musicOperationDescriptions[op] }}</p>
        <label>模型<select v-model="modelId"><option value="">请选择</option><option v-for="model in availableModels" :key="model.modelId" :value="model.modelId">{{ model.label }}</option></select></label>
        <p v-if="!availableModels.length">当前目录没有可用的音乐模型。</p>
        <label v-if="selected?.music?.variants?.length">档位<select v-model="variantId"><option v-for="variant in selected.music.variants" :key="variant.id" :value="variant.id">{{ variant.label }}</option></select></label>
        <label v-if="op === 'generate'">创作模式<select v-model="mode"><option value="simple" :disabled="selected?.music?.customOnly || selected?.music?.simpleMode === false">简单</option><option value="custom">自定义</option></select></label>
        <musicSources v-if="effectiveSourceModel?.sources.max || sources.length" v-model:sources="sources" :capabilities="effectiveSourceModel" :disabled="busy || locked || !enabled || !!pending" :features="musicFeatures" :contextKey="contextKey" :request="sourceRequest" :upload="uploadSource" />
        <label v-if="show('prompt')">提示词<textarea v-model="prompt" rows="4"></textarea></label>
        <label v-if="show('title')">标题<input v-model="title" /></label>
        <label v-if="show('style')">风格<textarea v-model="style" rows="3"></textarea></label>
        <label v-if="show('lyrics')">歌词<textarea v-model="lyrics" rows="5"></textarea></label>
        <label v-if="show('fullLyrics')">完整歌词<textarea v-model="fullLyrics" rows="5"></textarea></label>
        <label v-if="show('negativeTags')">排除风格<input v-model="negativeTags" /></label>
        <label v-if="show('vocalGender')">人声<select v-model="vocalGender"><option value="">默认</option><option value="m">男声</option><option value="f">女声</option></select></label>
        <label v-if="show('styleWeight')">风格权重<input v-model.number="styleWeight" type="number" min="0" max="1" step="0.01" /></label>
        <label v-if="show('weirdnessConstraint')">变化程度<input v-model.number="weirdnessConstraint" type="number" min="0" max="1" step="0.01" /></label>
        <label v-if="show('audioWeight')">音频权重<input v-model.number="audioWeight" type="number" min="0" max="1" step="0.01" /></label>
        <label v-if="show('duration')">时长（秒）<input v-model.number="duration" type="number" min="1" :max="selected?.music?.durationMax ?? 360" :step="selected?.music?.durationInteger || selected?.music?.customOnly ? 1 : 0.1" /></label>
        <label v-if="show('variety')">多样性<select v-model.number="variety"><option value="">默认</option><option v-for="n in [0, 1, 2, 3, 4]" :key="n" :value="n">{{ n }}</option></select></label>
        <label v-if="show('continueAt')">续写起点（秒）<input v-model.number="continueAt" type="number" min="0" step="0.1" /></label>
        <label v-if="show('infillStartS')">替换起点（秒）<input v-model.number="infillStartS" type="number" min="0" step="0.1" /></label>
        <label v-if="show('infillEndS')">替换终点（秒）<input v-model.number="infillEndS" type="number" min="0" step="0.1" /></label>
        <label v-if="show('stemName')">分轨<select v-model="stemName"><option value="">请选择</option><option v-for="name in stemNames" :key="name" :value="name">{{ stemLabels[name] }}</option></select></label>
        <label v-if="show('grabLyrics')"><input v-model="grabLyrics" type="checkbox" />提取歌词</label>
        <label v-if="show('instrumental')"><input v-model="instrumental" type="checkbox" :disabled="selected?.music?.instrumentalOnly" />纯音乐</label>
        <label v-if="show('backgroundMusic')"><input v-model="backgroundMusic" type="checkbox" />背景音乐</label>
        <label v-if="show('soundLoop')"><input v-model="soundLoop" type="checkbox" />循环音效</label>
        <label v-if="show('soundTempo')">节奏<input v-model.number="soundTempo" type="number" min="1" max="300" /></label>
        <label v-if="show('soundKey')">调性<select v-model="soundKey"><option value="">默认</option><option v-for="key in selected?.music?.soundKeys" :key="key">{{ key }}</option></select></label>
        <button class="primaryButton" :disabled="!selected">提交音乐任务</button>
      </fieldset>
    </form>
    <musicSifengPanel :draft="draft" :state="sifengDraft" :disabled="busy || locked || !enabled || !!pending" :feature="musicFeatures.sifeng" :featureReady="featureReady" :netease="musicFeatures.neteaseLyrics" assetBase="/api/cloud/music/lyrics" @netease="neteaseVisible = true" @error="message => error = message" />
    <neteaseDialog :modelValue="neteaseVisible" endpoint="/api/cloud/music" :request="musicSessionFetch" :contextKey="lyrics" :hasLyrics="!!lyrics?.trim()" @close="neteaseVisible = false" @import="importNetease" />
  </section>
</template>
<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { buildMusicInput, musicDraftSchema, musicOperations, musicOperationDescriptions, pairMusicModels, stemNames, stemLabels, type MusicDraft } from "@coda/music";
import { createSifengDraftState, editSifengLyrics } from "@coda/music/sifengDraft";
import musicSifengPanel from "@coda/node-shared/musicSifengPanel";
import musicSources from "@coda/node-shared/musicSources";
import neteaseDialog from "@coda/node-shared/neteaseDialog";
import { message, musicSessionFetch, musicTransport, request, sessionSnapshot, upload, type MediaModel } from "./api";
import type { MusicSource } from "@coda/music";
const props = defineProps<{ userId: string; projectId: string; enabled: boolean; locked?: boolean; selectedSource?: { id: string; source: MusicSource } }>();
const emit = defineEmits<{ accepted: []; failure: [message: string]; sourceConsumed: [id: string] }>();
const draft = reactive<MusicDraft>({ op: "generate", modelId: "", mode: "simple" });
const sifengDraft = reactive(createSifengDraftState());
const musicFeatures = ref({ sifeng: false, neteaseLyrics: false, bilibiliAudio: false, sourceUpload: false, workSources: false });
const featureReady = ref(false);
const modelsReady = ref(false);
const draftBlocked = ref(true);
const neteaseVisible = ref(false);
const models = ref<MediaModel[]>([]);
function field<K extends keyof MusicDraft>(key: K) { return computed({ get: () => draft[key], set: value => { draft[key] = value; } }); }
const op = field("op");
const modelId = field("modelId");
const variantId = field("variantId");
const mode = field("mode");
const prompt = field("prompt");
const title = field("title");
const style = field("style");
const lyrics = field("lyrics");
const fullLyrics = field("fullLyrics");
const negativeTags = field("negativeTags");
const vocalGender = field("vocalGender");
const styleWeight = field("styleWeight");
const weirdnessConstraint = field("weirdnessConstraint");
const audioWeight = field("audioWeight");
const duration = field("duration");
const variety = computed<number | "">({ get: () => draft.variety ?? "", set: value => { draft.variety = value === "" ? undefined : value as 0 | 1 | 2 | 3 | 4; } });
const continueAt = field("continueAt");
const infillStartS = field("infillStartS");
const infillEndS = field("infillEndS");
const stemName = field("stemName");
const grabLyrics = field("grabLyrics");
const instrumental = field("instrumental");
const backgroundMusic = field("backgroundMusic");
const soundLoop = field("soundLoop");
const soundTempo = field("soundTempo");
const soundKey = field("soundKey");
const busy = ref(false);
const error = ref("");
let disposed = false; const guardSession = sessionSnapshot();
function guard() { if (disposed) throw new DOMException("页面已切换", "AbortError"); guardSession(); }
const storageKey = `coda.music.pending:${JSON.stringify([props.userId, props.projectId])}`;
const pending = ref("");
const contextKey = JSON.stringify([props.userId, props.projectId]);
const sources = computed({ get: () => draft.sources ?? [], set: (value: MusicSource[]) => { draft.sources = value; } });
type MusicUpload = { name?: string; requestId: string; uploadId?: string; state: "unknown" | "awaiting_content" | "processing" | "ready" | "failed" | "deleted" | "expired"; bytes: number; mimeType?: string; durationMs?: number; expiresAt?: number; error?: string };
const sifengGenerateModelId = ref("");
const sifengGenerateModel = computed(() => models.value.find(item => item.modelId === sifengGenerateModelId.value)?.music);
const pairedCover = computed(() => sifengGenerateModel.value && models.value.find(item => item.music && pairMusicModels(sifengGenerateModel.value!, item.music))?.music);
const availableModels = computed(() => models.value.filter(item => item.music?.operations.includes(op.value) && (!sifengDraft.enabled || op.value !== "cover" || (!!sifengGenerateModel.value && pairMusicModels(sifengGenerateModel.value, item.music)))));
const selected = computed(() => availableModels.value.find(item => item.modelId === modelId.value));
const effectiveSourceModel = computed(() => sifengDraft.enabled && !draft.sources?.length ? pairedCover.value : selected.value?.music);
watch(() => [sifengDraft.enabled, draft.sources?.length ?? 0, draft.modelId, models.value, modelsReady.value, draftBlocked.value] as const, ([enabled, count, , , , blocked]) => {
  if (blocked) return;
  if (!enabled) { sifengGenerateModelId.value = ""; return; }
  const current = models.value.find(item => item.modelId === draft.modelId)?.music;
  if (draft.op === "generate" && current?.operations.includes("generate") && (!count || !sifengGenerateModelId.value)) sifengGenerateModelId.value = current.modelId;
  if (!sifengGenerateModelId.value && count && draft.op === "cover" && current?.operations.includes("cover")) {
    sifengGenerateModelId.value = models.value.find(item => item.music && pairMusicModels(item.music, current))?.modelId ?? "";
  }
  const generate = sifengGenerateModel.value;
  if (!generate) { if (modelsReady.value) error.value = "当前模型没有可配对的同家族司凤创作模型"; return; }
  if (count) {
    draft.op = "cover";
    if (!current || !pairMusicModels(generate, current)) {
      const cover = pairedCover.value;
      if (cover) draft.modelId = cover.modelId;
      else { draft.modelId = ""; error.value = "当前模型家族没有可用的翻唱模型"; }
    }
  } else {
    draft.op = "generate";
    draft.modelId = generate.modelId;
    if (!pairedCover.value && modelsReady.value) error.value = "当前模型家族没有可用的翻唱模型";
  }
}, { flush: "sync" });
watch([availableModels, modelsReady], ([values, ready]) => { if (ready && !(sifengDraft.enabled && draft.op === "cover" && !sifengGenerateModel.value) && !values.some(item => item.modelId === modelId.value)) modelId.value = values[0]?.modelId ?? ""; });
watch([selected, modelsReady, () => draftBlocked.value], ([value, ready, blocked]) => {
  const music = value?.music;
  if (music?.customOnly || music?.simpleMode === false) mode.value = "custom";
  if (music?.instrumentalOnly) instrumental.value = true;
  if (ready && !blocked && music) {
    if (!music?.variants?.length) variantId.value = undefined;
    else if (!music.variants.some(item => item.id === variantId.value)) variantId.value = music.defaultVariantId ?? music.variants[0]!.id;
  }
});
async function sourceRequest(action: string, input?: unknown) {
  guard();
  const connection = action.startsWith("connection/");
  const result = await request(`music/${action}${action === "works" ? `?${new URLSearchParams({ projectId: props.projectId })}` : ""}`, connection && action === "connection/status" || action === "works" ? {} : { method: "POST", body: connection ? input : { ...(input as object), projectId: props.projectId } });
  guard();
  return result;
}
async function uploadSource(file: File, requestId: string) {
  guard();
  if (props.locked || !props.enabled) throw new Error("当前工程只读或生成不可用");
  const asset = await upload(props.projectId, file, requestId);
  guard();
  const result = await sourceRequest("uploads/create", { requestId, assetId: asset.id });
  guard();
  return result as MusicUpload;
}
async function refreshCatalog() {
  try {
    const [values, config] = await Promise.all([request<MediaModel[]>("media/models"), request<typeof musicFeatures.value>("music/config")]);
    guard(); models.value = values; musicFeatures.value = config; modelsReady.value = true; featureReady.value = true;
  } catch (cause) { if (!disposed) error.value = message(cause); }
}
function show(key: string) {
  const item = musicOperations.find(item => item.op === op.value)!; const music = selected.value?.music;
  if (!(item.required as readonly string[]).includes(key) && !(item.optional as readonly string[]).includes(key)) return false;
  if (music && !music.supportedParams.includes(key)) return false;
  if (music?.customOnly && ["negativeTags", "vocalGender", "styleWeight", "weirdnessConstraint", "audioWeight", "variety"].includes(key)) return false;
  if ((instrumental.value || music?.instrumentalOnly) && ["lyrics", "vocalGender", "audioWeight"].includes(key)) return false;
  if (op.value === "generate" && (mode.value === "simple" ? !["prompt", "instrumental", "vocalGender", "soundTempo", "duration"].includes(key) : key === "prompt")) return false;
  if (key === "grabLyrics" && music && !music.grabLyrics) return false;
  return true;
}
async function lookup() { try { if (!navigator.locks) throw new Error("浏览器不支持跨标签页安全查询"); await navigator.locks.request(storageKey, async () => { guard(); const id = localStorage.getItem(storageKey); if (!id) { pending.value = ""; return; } const rows = await request<{ state?: string }[]>("tasks/status", { method: "POST", body: { projectId: props.projectId, requestIds: [id] } }); guard(); if (!rows[0]?.state) throw new Error("尚未查到原任务，请保留原请求标识"); if (localStorage.getItem(storageKey) === id) localStorage.removeItem(storageKey); pending.value = ""; }); guard(); emit("accepted"); } catch (cause) { if (!disposed) error.value = message(cause); } }
const draftStorageKey = `coda.music.draft:${JSON.stringify([props.userId, props.projectId])}`;
function saveDraft() {
  if (draftBlocked.value) return;
  try { localStorage.setItem(draftStorageKey, JSON.stringify({ draft, sifengDraft, sifengGenerateModelId: sifengGenerateModelId.value })); }
  catch (cause) { if (!disposed) error.value = message(cause); }
}
watch([draft, sifengDraft, sifengGenerateModelId], saveDraft, { deep: true, flush: "sync" });
function resetDraft() {
  if (!window.confirm("重置将替换本机保存的音乐草稿，是否继续？")) return;
  try { guard(); localStorage.removeItem(draftStorageKey); Object.keys(draft).forEach(key => delete draft[key as keyof MusicDraft]); Object.assign(draft, { op: "generate", modelId: "", mode: "simple" }); Object.keys(sifengDraft).forEach(key => delete sifengDraft[key as keyof typeof sifengDraft]); Object.assign(sifengDraft, createSifengDraftState()); draftBlocked.value = false; saveDraft(); }
  catch (cause) { error.value = message(cause); }
}
function importNetease(value: { text: string }) {
  if (!sifengDraft.enabled) return;
  editSifengLyrics(value.text, draft, sifengDraft);
  neteaseVisible.value = false;
}
async function submit() {
  if (!selected.value?.music || props.locked || !props.enabled || draftBlocked.value || pending.value || busy.value) return;
  if (sifengDraft.enabled && draft.sources?.length) {
    const cover = selected.value.music;
    if (draft.op !== "cover" || !sifengGenerateModel.value || !pairMusicModels(sifengGenerateModel.value, cover)) { error.value = "司凤来源需要原创作模型同家族的翻唱模型"; return; }
  }
  if (sifengDraft.enabled && !featureReady.value) { error.value = "音乐功能配置尚未加载，无法提交司凤草稿"; return; }
  if (sifengDraft.enabled && sifengDraft.previous?.japanesePending) { error.value = "日文读音资源尚未就绪，请等待加载完成"; return; }
  busy.value = true; error.value = "";
  try {
    const input = buildMusicInput(draft, selected.value.music);
    if (!navigator.locks) throw new Error("浏览器不支持跨标签页安全提交");
    await navigator.locks.request("coda.cloud.cookie", { mode: "shared" }, () => navigator.locks.request(storageKey, async () => {
      guard();
      const previous = localStorage.getItem(storageKey);
      if (previous) { pending.value = previous; throw new Error("请先查询原任务"); }
      const requestId = crypto.randomUUID(); localStorage.setItem(storageKey, requestId); pending.value = requestId;
      try {
        const result = await musicTransport.submit(props.projectId, { kind: "music", input, requestId }, AbortSignal.timeout(30000));
        if (result.taskId !== requestId) throw new Error("音乐任务响应标识无效，请查询原任务");
      } catch (cause) {
        guard();
        const evidence = (cause as { data?: { requestId?: unknown; taskNotCreated?: unknown } })?.data;
        if (evidence?.taskNotCreated === true && evidence.requestId === requestId && localStorage.getItem(storageKey) === requestId) { localStorage.removeItem(storageKey); pending.value = ""; }
        throw cause;
      }
      guard(); if (localStorage.getItem(storageKey) === requestId) localStorage.removeItem(storageKey); pending.value = "";
    }));
    guard(); emit("accepted");
  } catch (cause) { if (!disposed) error.value = message(cause); }
  finally { busy.value = false; }
}
function parseDraft(value: unknown) {
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("草稿结构无效");
  const raw = value as Record<string, unknown>;
  const numeric = ["styleWeight", "weirdnessConstraint", "audioWeight", "duration", "variety", "continueAt", "infillStartS", "infillEndS", "soundTempo"] as const;
  const normalized = { ...raw };
  for (const key of numeric) if (normalized[key] === "") normalized[key] = undefined;
  if (normalized.vocalGender === "") normalized.vocalGender = undefined;
  if (normalized.modelId === "") normalized.modelId = undefined;
  const parsed = musicDraftSchema.partial().safeParse({ ...normalized, ...Object.fromEntries(numeric.map(key => [key, undefined])) });
  if (!parsed.success) throw new Error("草稿结构无效");
  for (const key of numeric) if (normalized[key] !== undefined && (typeof normalized[key] !== "number" || !Number.isFinite(normalized[key]))) throw new Error("草稿数字无效");
  return { ...parsed.data, ...Object.fromEntries(numeric.filter(key => normalized[key] !== undefined).map(key => [key, normalized[key]])), ...(raw.modelId === "" ? { modelId: "" } : {}) };
}
function restoreDraft() {
  draftBlocked.value = true;
  try {
    guard();
    const saved: unknown = JSON.parse(localStorage.getItem(draftStorageKey) ?? "null");
    if (saved === null) { draftBlocked.value = false; return; }
    if (!saved || typeof saved !== "object" || !("draft" in saved)) throw new Error("草稿结构无效");
    const restored = parseDraft(saved.draft);
    let restoredState: Record<string, unknown> | undefined;
    if ("sifengDraft" in saved && saved.sifengDraft !== undefined) {
      if (!saved.sifengDraft || typeof saved.sifengDraft !== "object" || Array.isArray(saved.sifengDraft)) throw new Error("司凤草稿结构无效");
      const state = saved.sifengDraft as Record<string, unknown>;
      const previous = state.previous;
      const original = state.original === undefined ? undefined : parseDraft(state.original);
      const validPrevious = previous === undefined || (previous !== null && typeof previous === "object" && "raw" in previous && typeof previous.raw === "string" && "result" in previous && typeof previous.result === "string" && "mode" in previous && ["homophone", "pinyin", "structure"].includes(String(previous.mode)) && "japanesePending" in previous && typeof previous.japanesePending === "boolean" && "applied" in previous && typeof previous.applied === "boolean" && "style" in previous && typeof previous.style === "string" && "styleWeight" in previous && typeof previous.styleWeight === "number" && "audioWeight" in previous && typeof previous.audioWeight === "number" && "variety" in previous && typeof previous.variety === "number");
      if (typeof state.enabled !== "boolean" || !["transparent", "sifeng", "transparent-power", "sunken-dj"].includes(String(state.preset)) || (state.mode !== undefined && !["homophone", "pinyin", "structure"].includes(String(state.mode))) || typeof state.modeExplicit !== "boolean" || typeof state.source !== "string" || !validPrevious) throw new Error("司凤草稿结构无效");
      restoredState = { enabled: state.enabled, preset: state.preset, mode: state.mode, modeExplicit: state.modeExplicit, source: state.source, previous, original };
    }
    if ("sifengGenerateModelId" in saved && typeof saved.sifengGenerateModelId !== "string") throw new Error("司凤模型标识无效");
    sifengGenerateModelId.value = "sifengGenerateModelId" in saved ? saved.sifengGenerateModelId as string : "";
    Object.assign(draft, restored);
    if (restoredState) Object.assign(sifengDraft, restoredState);
    draftBlocked.value = false;
  } catch (cause) { if (!disposed) error.value = `草稿读取失败：${message(cause)}`; }
}
watch([() => props.selectedSource, draftBlocked], ([selection, blocked]) => {
  if (!selection || blocked) return;
  try {
    guard();
    if (!draft.sources?.length) draft.sources = [selection.source];
    else error.value = "草稿已有来源，请手动选择作品";
    emit("sourceConsumed", selection.id);
  } catch (cause) { if (!disposed) error.value = message(cause); }
}, { immediate: true });
onMounted(async () => {
  try { pending.value = localStorage.getItem(storageKey) ?? ""; } catch (cause) { error.value = message(cause); }
  restoreDraft();
  await refreshCatalog();
});
onBeforeUnmount(() => { disposed = true; });
</script>
