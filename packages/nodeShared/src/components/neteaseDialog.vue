<template>
  <dialog ref="dialog" class="neteaseDialog" aria-labelledby="neteaseTitle" @cancel.prevent="close" @close="emit('close')">
    <h2 id="neteaseTitle">网易云取词</h2>
    <form @submit.prevent="search">
      <label for="neteaseQuery">歌曲、歌手或专辑</label>
      <div class="searchRow">
        <input id="neteaseQuery" ref="queryInput" v-model="query" maxlength="80" autocomplete="off" :disabled="searching" />
        <button type="submit" :disabled="searching || !query.trim()">{{ searching ? "搜索中…" : "搜索" }}</button>
        <button type="button" @click="close">关闭</button>
      </div>
    </form>
    <p v-if="status" :role="failed ? 'alert' : 'status'">{{ status }}</p>
    <ul v-if="songs.length" class="songList" aria-label="搜索结果">
      <li v-for="song in songs" :key="song.id">
        <strong>{{ song.name }}</strong>
        <span>{{ song.artists }}<template v-if="song.album"> · {{ song.album }}</template><template v-if="song.durationMilliseconds"> · {{ duration(song.durationMilliseconds) }}</template></span>
        <button type="button" :disabled="fetching" @click="prepare(song)">{{ fetching && selected?.id === song.id ? "取词中…" : "取歌词" }}</button>
      </li>
    </ul>
    <section v-if="preview" class="lyricsPreview" aria-label="歌词预览">
      <h3>{{ selected?.name }}</h3>
      <pre>{{ preview }}</pre>
      <button type="button" :disabled="importing" @click="confirmImport">{{ importing ? "导入中…" : "使用这份歌词" }}</button>
    </section>
  </dialog>
</template>

<script setup lang="ts">
import { nextTick, onBeforeUnmount, ref, watch } from "vue";

type Song = { id: string; name: string; artists: string; album: string; durationMilliseconds: number };
type Prepared = { song: { name: string }; rawLrc: string; rawTranslationLrc: string; lyrics: string; translationLyrics: string };
const props = defineProps<{ modelValue: boolean; endpoint: string; directory?: string; hasLyrics: boolean; request: (url: string, init?: RequestInit) => Promise<Response>; contextKey?: unknown }>();
const emit = defineEmits<{ close: []; import: [value: { text: string; name: string }] }>();
const dialog = ref<HTMLDialogElement>();
const queryInput = ref<HTMLInputElement>();
const query = ref("");
const songs = ref<Song[]>([]);
const selected = ref<Song>();
const preview = ref("");
const status = ref("");
const failed = ref(false);
const searching = ref(false);
const fetching = ref(false);
const importing = ref(false);
let controller: AbortController | undefined;
let revision = 0;

function invalidate() {
  revision++;
  controller?.abort();
  controller = undefined;
  searching.value = false;
  fetching.value = false;
  importing.value = false;
  songs.value = [];
  selected.value = undefined;
  preview.value = "";
  status.value = "";
  failed.value = false;
}

watch(() => props.modelValue, async visible => {
  invalidate();
  if (visible) {
    const current = revision;
    await nextTick();
    if (current !== revision || !props.modelValue) return;
    if (!dialog.value?.open) dialog.value?.showModal();
    queryInput.value?.focus();
  } else if (dialog.value?.open) dialog.value.close();
}, { immediate: true, flush: "sync" });
watch(() => [props.directory, props.endpoint, props.contextKey, props.hasLyrics], invalidate, { flush: "sync" });
onBeforeUnmount(invalidate);

function close() {
  invalidate();
  if (dialog.value?.open) dialog.value.close();
  else emit("close");
}

function message(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

async function call<T>(path: string, init?: RequestInit): Promise<T> {
  controller?.abort();
  controller = new AbortController();
  const current = ++revision;
  const url = new URL(path, location.origin);
  if (props.directory) url.searchParams.set("directory", props.directory);
  const response = await props.request(url.toString(), { ...init, signal: controller.signal, credentials: "same-origin" });
  const result = await response.json().catch(() => null);
  if (current !== revision) throw new DOMException("请求已过期", "AbortError");
  if (!response.ok || !result || result.code !== 200) throw new Error(result?.message || `取词请求失败（HTTP ${response.status}）`);
  return result.data as T;
}

async function search() {
  if (searching.value || !query.value.trim()) return;
  searching.value = true;
  fetching.value = false;
  failed.value = false;
  status.value = "正在搜索…";
  songs.value = [];
  preview.value = "";
  selected.value = undefined;
  const pending = call<{ songs: Song[] }>(`${props.endpoint}/search?q=${encodeURIComponent(query.value.trim())}`);
  const current = revision;
  try {
    const result = await pending;
    if (current !== revision) return;
    songs.value = result.songs;
    status.value = result.songs.length ? `找到 ${result.songs.length} 首歌曲` : "没有找到可搜索的歌曲，请换一个关键词";
  } catch (cause) {
    if (current !== revision || (cause as { name?: string }).name === "AbortError") return;
    failed.value = true;
    status.value = message(cause);
  } finally { if (current === revision) searching.value = false; }
}

async function prepare(song: Song) {
  if (fetching.value) return;
  fetching.value = true;
  failed.value = false;
  selected.value = song;
  preview.value = "";
  status.value = "正在取回歌词…";
  const pending = call<Prepared>(`${props.endpoint}/prepare`, {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ songId: song.id, ...(props.directory ? { directory: props.directory } : {}) }),
  });
  const current = revision;
  try {
    const result = await pending;
    if (current !== revision || selected.value?.id !== song.id) return;
    if (result.song.name && result.song.name !== song.name) throw new Error("返回歌曲与当前选择不一致");
    const text = [result.rawLrc, result.rawTranslationLrc, result.lyrics, result.translationLyrics].find(value => value.trim());
    if (!text) throw new Error("这首歌曲没有可用歌词");
    preview.value = text;
    status.value = "歌词已取回，请预览后确认使用";
  } catch (cause) {
    if (current !== revision || (cause as { name?: string }).name === "AbortError") return;
    failed.value = true;
    status.value = message(cause);
  } finally { if (current === revision) fetching.value = false; }
}

function confirmImport() {
  if (!preview.value || !selected.value || importing.value) return;
  if (props.hasLyrics && !window.confirm("将替换当前原词及处理结果，是否继续？")) return;
  importing.value = true;
  try { emit("import", { text: preview.value, name: selected.value.name }); }
  finally { importing.value = false; }
}

function duration(milliseconds: number) {
  const seconds = Math.round(milliseconds / 1000);
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}
</script>

<style scoped lang="scss">
.neteaseDialog {
  width: min(640px, calc(100vw - 24px));
  max-height: 84vh;
  padding: var(--uiSpace20);
  overflow: auto;
  border: 0;
  border-radius: var(--uiRadiusLg);
  background: var(--uiBgElevated);
  color: var(--uiTextPrimary);
  box-shadow: var(--uiShadowModal);
  font-size: var(--uiFontBodySm);

  &::backdrop {
    background: var(--uiScrim);
  }

  h2 {
    margin: 0 0 var(--uiSpace12);
    font-size: var(--uiFontTitle);
    line-height: var(--uiLineTitle);
    font-weight: 600;
  }

  h3 {
    margin: 0 0 var(--uiSpace8);
    font-size: var(--uiFontTitleSm);
    line-height: var(--uiLineTitleSm);
    font-weight: 600;
  }

  p {
    margin: 0 0 var(--uiSpace12);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  form {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    margin-bottom: var(--uiSpace12);

    label {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      font-weight: 500;
    }
  }

  button,
  input {
    font: inherit;
  }

  button {
    height: 32px;
    padding: 0 14px;
    border: 0;
    border-radius: var(--uiRadiusFull);
    color: var(--uiTextPrimary);
    background: var(--uiFillDefault);
    font-size: var(--uiFontLabel);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover:not(:disabled) {
      background: var(--uiFillStrong);
    }

    &:focus-visible:not(:disabled) {
      outline: none;
      background: var(--uiBrandContainer);
    }

    &:disabled {
      cursor: not-allowed;
      opacity: 0.4;
    }
  }

  button[type="submit"] {
    color: var(--uiTextOnInk);
    background: var(--uiInkFill);

    &:hover:not(:disabled) {
      background: color-mix(in srgb, var(--uiInkFill) 92%, var(--uiTextOnInk));
    }

    &:active:not(:disabled),
    &:focus-visible:not(:disabled) {
      outline: none;
      background: var(--uiInkFillPressed);
    }
  }

  .searchRow {
    display: flex;
    gap: var(--uiSpace8);
    align-items: center;

    input {
      flex: 1;
      min-width: 0;
      height: 32px;
      padding: 0 12px;
      border: 0;
      border-radius: var(--uiRadiusControl);
      color: var(--uiTextPrimary);
      background: var(--uiFillDefault);
      caret-color: var(--uiBrand);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

      &:hover:not(:disabled) {
        background: var(--uiFillStrong);
      }

      &:focus,
      &:focus-visible {
        outline: none;
        background: var(--uiBgElevated);
        box-shadow: none;
      }
    }
  }

  .songList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    max-height: 280px;
    overflow: auto;
    margin: 0 0 var(--uiSpace12);
    padding: 0;
    list-style: none;

    li {
      display: grid;
      grid-template-columns: 1fr auto;
      align-items: center;
      gap: 2px var(--uiSpace10);
      padding: var(--uiSpace8) var(--uiSpace10);
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);

      strong {
        font-size: var(--uiFontBodySm);
        font-weight: 500;
      }

      span {
        font-size: var(--uiFontLabel);
        color: var(--uiTextSecondary);
      }

      button {
        grid-row: 1 / 3;
        grid-column: 2;
      }
    }
  }

  .lyricsPreview {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    padding-top: var(--uiSpace12);

    pre {
      margin: 0;
      padding: var(--uiSpace12);
      max-height: 220px;
      overflow: auto;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      font: inherit;
      font-size: var(--uiFontLabel);
      line-height: 1.6;
      white-space: pre-wrap;
    }

    button {
      align-self: flex-end;
      color: var(--uiTextOnInk);
      background: var(--uiInkFill);

      &:hover:not(:disabled) {
        background: color-mix(in srgb, var(--uiInkFill) 92%, var(--uiTextOnInk));
      }

      &:active:not(:disabled),
      &:focus-visible:not(:disabled) {
        outline: none;
        background: var(--uiInkFillPressed);
      }
    }
  }
}
</style>
