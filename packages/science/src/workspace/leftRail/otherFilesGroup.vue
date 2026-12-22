<template>
  <section v-if="rows.length || errorText" class="otherFiles" aria-label="其他文件">
    <div class="groupHeader">其他文件</div>
    <p v-if="errorText" class="groupNote" role="alert">{{ errorText }}</p>
    <ul v-else class="fileList">
      <li v-for="row in rows" :key="row.relPath">
        <button
          type="button"
          class="fileRow"
          :class="{ active: activePath === row.relPath }"
          :style="{ paddingLeft: `calc(var(--uiSpace8) + ${row.depth * 14}px)` }"
          :title="row.relPath"
          :aria-expanded="row.kind === 'dir' ? row.open : undefined"
          @click="onRowClick(row)">
          <icon-chevron-right v-if="row.kind === 'dir'" :size="13" class="chevron" :class="{ open: row.open }" aria-hidden="true" />
          <icon-folder v-if="row.kind === 'dir'" :size="15" class="fileIcon" aria-hidden="true" />
          <icon-file v-else :size="15" class="fileIcon leaf" aria-hidden="true" />
          <span class="fileName">{{ row.name }}</span>
        </button>
      </li>
    </ul>
    <p v-if="!errorText && truncated" class="groupNote">部分文件夹条目过多，只显示前 300 项</p>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { IconChevronRight, IconFile, IconFolder } from "@tabler/icons-vue";
import {
  isAbortError,
  scienceApi,
  scienceErrorMessage,
  type ScienceMarkdownItem,
  type WorkspaceFileEntry,
  type WorkspaceFileListing,
} from "../../api";
import { useScienceHost } from "../../host";

type FileRow = WorkspaceFileEntry & { depth: number; open: boolean };

const { toast } = useScienceHost();

// refreshKey：工作区目录树每次刷新后换新，随之重读已展开的文件夹。
const props = defineProps<{ directory: string; refreshKey: unknown; activePath?: string | null }>();
const emit = defineEmits<{ select: [item: ScienceMarkdownItem] }>();

const listings = ref(new Map<string, WorkspaceFileListing>());
const expanded = ref(new Set<string>());
const errorText = ref("");
let controller = new AbortController();

const rows = computed(() => {
  const out: FileRow[] = [];
  const walk = (dir: string, depth: number) => {
    for (const entry of listings.value.get(dir)?.entries ?? []) {
      const open = entry.kind === "dir" && expanded.value.has(entry.relPath);
      out.push({ ...entry, depth, open });
      if (open) walk(entry.relPath, depth + 1);
    }
  };
  walk("", 0);
  return out;
});
const truncated = computed(() => [...listings.value.values()].some(item => item.truncated));

watch(
  () => [props.directory, props.refreshKey] as const,
  ([directory], old) => {
    controller.abort();
    controller = new AbortController();
    if (directory !== old?.[0]) {
      listings.value = new Map();
      expanded.value = new Set();
      errorText.value = "";
    }
    if (directory && props.refreshKey && !directory.startsWith("guidePreview://")) void reload(controller.signal);
  },
  { immediate: true },
);

onBeforeUnmount(() => controller.abort());

async function reload(signal: AbortSignal) {
  const directory = props.directory;
  try {
    const root = await scienceApi.listWorkspaceFiles(directory, "", signal);
    // 已展开的文件夹可能已被删除或改名，读不到就收起。
    const nested = await Promise.all(
      [...expanded.value].map(path => scienceApi.listWorkspaceFiles(directory, path, signal).catch(() => null)),
    );
    if (signal.aborted) return;
    const loaded = nested.filter((item): item is WorkspaceFileListing => Boolean(item));
    listings.value = new Map([root, ...loaded].map(item => [item.path, item]));
    expanded.value = new Set(loaded.map(item => item.path));
    errorText.value = "";
  } catch (error) {
    if (signal.aborted || isAbortError(error)) return;
    errorText.value = scienceErrorMessage(error, "读取其他文件失败");
  }
}

async function onRowClick(row: FileRow) {
  if (row.kind === "file") {
    emit("select", {
      path: row.relPath,
      slug: row.name,
      title: row.name,
      kind: "manuscript",
      readOnlyOriginal: true,
      workspaceFile: true,
    });
    return;
  }
  if (row.open) {
    expanded.value = new Set([...expanded.value].filter(path => path !== row.relPath));
    return;
  }
  const { signal } = controller;
  try {
    const listing = await scienceApi.listWorkspaceFiles(props.directory, row.relPath, signal);
    if (signal.aborted) return;
    listings.value = new Map(listings.value).set(row.relPath, listing);
    expanded.value = new Set(expanded.value).add(row.relPath);
  } catch (error) {
    if (signal.aborted || isAbortError(error)) return;
    toast.error(scienceErrorMessage(error, "读取文件夹失败"));
  }
}
</script>

<style scoped lang="scss">
.otherFiles {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);

  .groupHeader {
    padding: 0 var(--uiSpace6);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    font-weight: 600;
  }

  .groupNote {
    margin: 0;
    padding: 0 var(--uiSpace6);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
  }

  .fileList {
    display: flex;
    flex-direction: column;
    margin: 0;
    padding: 0;
    list-style: none;

    .fileRow {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      width: 100%;
      min-height: 28px;
      padding: var(--uiSpace4) var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      line-height: 1.4;
      text-align: left;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover { background: var(--uiFillSubtle); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); }
      &.active { background: var(--uiFillDefault); font-weight: 600; }

      .chevron {
        flex-shrink: 0;
        color: var(--uiTextTertiary);
        transition: transform var(--uiDurationFast) var(--uiEaseStandard);

        &.open { transform: rotate(90deg); }
      }

      .fileIcon {
        flex-shrink: 0;
        color: var(--uiTextTertiary);

        &.leaf { margin-left: calc(13px + var(--uiSpace6)); }
      }

      .fileName {
        min-width: 0;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }
  }
}
</style>
