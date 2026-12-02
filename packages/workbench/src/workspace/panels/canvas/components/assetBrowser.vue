<template>
  <div class="assetBrowser" role="region" aria-label="素材库">
    <aside class="browserSidebar" aria-label="素材目录">
      <div class="sidebarTitle">素材库</div>
      <button class="allAssets" :class="{ active: folder === '.' }" type="button" :disabled="navigationLocked" @click="navigateTo('.')">
        <icon-layout-grid :size="16" aria-hidden="true" />
        <span>全部素材</span>
        <span class="assetCount">{{ allFiles.length }}</span>
      </button>
      <div class="directoryHeading"><span>文件夹</span><span>{{ allEntries.length - allFiles.length }}</span></div>
      <el-scrollbar class="directoryScroll">
        <el-tree class="directoryTree" :data="directoryTree" nodeKey="path" :props="{ label: 'name' }" :icon="IconChevronRight" :currentNodeKey="folder === '.' ? undefined : folder" :expandOnClickNode="false" defaultExpandAll highlightCurrent emptyText="" @nodeClick="selectDirectory">
          <template #default="{ data, node }">
            <span class="directoryEntry" :title="data.name" :aria-disabled="navigationLocked" @contextmenu.prevent.stop="emit('menu', $event, data.source)">
              <component :is="node.expanded && !node.isLeaf ? IconFolderOpen : IconFolder" :size="16" aria-hidden="true" />
              <span>{{ data.name }}</span>
            </span>
          </template>
        </el-tree>
      </el-scrollbar>
    </aside>

    <section class="browserMain">
      <header class="browserHeader">
        <nav class="breadcrumb" aria-label="当前目录">
          <button type="button" :disabled="navigationLocked" @click="navigateTo('.')">素材库</button>
          <template v-for="part in breadcrumb" :key="part.path">
            <icon-chevron-right :size="13" aria-hidden="true" />
            <button type="button" :disabled="navigationLocked" :aria-current="part.path === folder ? 'page' : undefined" @click="navigateTo(part.path)">{{ part.name }}</button>
          </template>
        </nav>
        <div class="headingRow">
          <div class="directoryTitle">
            <div class="titleLine">
              <h2>{{ currentDirectory?.name ?? '全部素材' }}</h2>
              <el-button v-if="currentDirectory" class="directoryMore" text :icon="IconDots" :aria-label="'更多 ' + currentDirectory.name" title="目录操作" @click="emit('menu', $event, currentDirectory)" />
            </div>
            <p>{{ scopeFiles.length }} 个素材<span v-if="scopeDirectories.length"> · {{ scopeDirectories.length }} 个文件夹</span></p>
          </div>
          <div class="headerActions">
            <el-input v-model="searchQuery" class="searchInput" :prefixIcon="IconSearch" :placeholder="folder === '.' ? '搜索全部素材' : '搜索当前文件夹'" aria-label="搜索素材" clearable @keydown.esc.stop="searchQuery = ''" />
            <el-button class="createButton" :icon="IconFolderPlus" :disabled="newFolderParent !== undefined || loading" @click="emit('startFolder')">新建文件夹</el-button>
          </div>
        </div>
        <div class="filterRow" role="group" aria-label="素材类型">
          <button v-for="item in filters" :key="item.value" class="filterButton" :class="{ active: selectedKind === item.value }" type="button" :aria-pressed="selectedKind === item.value" @click="selectedKind = item.value">
            {{ item.label }}<span>{{ item.count }}</span>
          </button>
        </div>
      </header>

      <form v-if="newFolderParent !== undefined" class="newFolderRow" @submit.prevent="emit('saveFolder')">
        <icon-folder-plus :size="20" aria-hidden="true" />
        <el-input ref="folderInput" v-model="newFolderName" class="folderNameInput" aria-label="新文件夹名称" :disabled="folderSaving" @keydown.esc.prevent.stop="emit('cancelFolder')" />
        <actionButton variant="ink" size="medium" nativeType="submit" :loading="folderSaving" :disabled="!newFolderName.trim()">创建</actionButton>
        <actionButton variant="ghost" size="medium" :disabled="folderSaving" @click="emit('cancelFolder')">取消</actionButton>
      </form>

      <el-scrollbar v-loading="loading" class="assetScroll" aria-label="素材列表">
        <div v-if="displayEntries.length" class="assetGrid">
          <article v-for="entry in displayEntries" :key="entry.path" class="assetCard" :draggable="entry.type === 'file'" @dragstart="emit('drag', $event, entry)" @contextmenu.prevent.stop="emit('menu', $event, entry)">
            <component :is="entry.type === 'directory' || mediaKind(entry) ? 'button' : 'div'" class="assetOpen" :type="entry.type === 'directory' || mediaKind(entry) ? 'button' : undefined" :disabled="entry.type === 'directory' && navigationLocked" :aria-label="entry.type === 'directory' ? '打开文件夹 ' + entry.name : mediaKind(entry) ? '预览素材 ' + entry.name : undefined" @click="openEntry(entry)">
              <span class="assetVisual" :class="entry.type === 'directory' ? 'folderVisual' : mediaKind(entry) + 'Visual'">
                <el-image v-if="mediaKind(entry) === 'image'" class="assetImage" :src="assetUrl(entry.path)" fit="cover" loading="lazy" draggable="false">
                  <template #error><span class="imageError"><icon-photo :size="38" aria-hidden="true" /></span></template>
                </el-image>
                <icon-folder v-else-if="entry.type === 'directory'" :size="58" stroke="1.25" aria-hidden="true" />
                <template v-else-if="mediaKind(entry) === 'video'"><mentionThumbnail class="assetVideo" :thumbnail="{ url: entry.path, mimeType: mentionAssetType(entry.path).mimeType }" globalAsset><icon-video class="mediaBackdrop" :size="76" stroke="1" aria-hidden="true" /></mentionThumbnail><span class="playButton"><icon-player-play :size="22" fill="currentColor" aria-hidden="true" /></span></template>
                <icon-music v-else-if="mediaKind(entry) === 'audio'" :size="52" stroke="1.25" aria-hidden="true" />
                <icon-file v-else :size="52" stroke="1.25" aria-hidden="true" />
                <span v-if="mediaKind(entry)" class="mediaBadge">{{ typeLabel(entry) }}</span>
              </span>
              <span class="assetName" :title="entry.name">{{ entry.name }}</span>
            </component>
            <div class="cardFooter">
              <span class="assetDetails" :title="entry.path">{{ entry.type === 'directory' ? `${entry.children?.length ?? 0} 个项目` : folder === '.' && entry.path.includes('/') ? entry.path.slice(0, entry.path.lastIndexOf('/')) : typeLabel(entry) }}</span>
              <el-button class="moreButton" text :icon="IconDots" :aria-label="'更多 ' + entry.name" title="更多操作" @click="emit('menu', $event, entry)" />
            </div>
          </article>
        </div>
        <div v-else-if="!loading" class="emptyState">
          <icon-search v-if="searchQuery.trim()" :size="40" stroke="1.25" aria-hidden="true" />
          <icon-folder v-else :size="44" stroke="1.25" aria-hidden="true" />
          <span>{{ searchQuery.trim() ? '没有找到匹配的素材' : '暂无素材' }}</span>
        </div>
      </el-scrollbar>
    </section>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import type { InputInstance } from "element-plus";
import { IconChevronRight, IconDots, IconFile, IconFolder, IconFolderOpen, IconFolderPlus, IconLayoutGrid, IconMusic, IconPhoto, IconPlayerPlay, IconSearch, IconVideo } from "@tabler/icons-vue";
import { mentionAssetType } from "@coda/contracts/agent/mentionSources";
import { useHost } from "../../../../host";

const { components: { actionButton, mentionThumbnail } } = useHost();

type AssetEntry = { name: string; path: string; type: "file" | "directory"; children?: AssetEntry[]; draft?: boolean };
type MediaKind = "image" | "audio" | "video";
type DirectoryEntry = { name: string; path: string; children: DirectoryEntry[]; source: AssetEntry };

const props = defineProps<{
  entries: AssetEntry[];
  loading?: boolean;
  newFolderParent?: string;
  folderSaving?: boolean;
  mediaKind: (entry: AssetEntry) => MediaKind | undefined;
  assetUrl: (path: string) => string;
}>();
const folder = defineModel<string>("folder", { default: "." });
const searchQuery = defineModel<string>("searchQuery", { default: "" });
const newFolderName = defineModel<string>("newFolderName", { default: "" });
const emit = defineEmits<{
  startFolder: [];
  saveFolder: [];
  cancelFolder: [];
  preview: [entry: AssetEntry];
  menu: [event: MouseEvent, entry: AssetEntry];
  drag: [event: DragEvent, entry: AssetEntry];
}>();

const folderInput = ref<InputInstance>();
const selectedKind = ref<"all" | MediaKind | "other">("all");
const navigationLocked = computed(() => props.folderSaving || props.newFolderParent !== undefined);
const allEntries = computed(() => {
  const items: AssetEntry[] = [];
  function collectEntries(entries: AssetEntry[]) {
    for (const entry of entries) {
      if (entry.draft) continue;
      items.push(entry);
      if (entry.children) collectEntries(entry.children);
    }
  }
  collectEntries(props.entries);
  return items;
});
const allFiles = computed(() => allEntries.value.filter(entry => entry.type === "file"));
const currentDirectory = computed(() => allEntries.value.find(entry => entry.path === folder.value && entry.type === "directory"));
const scopeEntries = computed(() => folder.value === "." ? allFiles.value : (currentDirectory.value?.children ?? []).filter(entry => !entry.draft));
const scopeFiles = computed(() => scopeEntries.value.filter(entry => entry.type === "file"));
const scopeDirectories = computed(() => scopeEntries.value.filter(entry => entry.type === "directory"));
const directoryTree = computed(() => {
  function foldersOnly(entries: AssetEntry[]): DirectoryEntry[] {
    return entries.filter(entry => entry.type === "directory" && !entry.draft).map(entry => ({ name: entry.name, path: entry.path, children: foldersOnly(entry.children ?? []), source: entry }));
  }
  return foldersOnly(props.entries);
});
const breadcrumb = computed(() => folder.value === "." ? [] : folder.value.split("/").map((name, index, parts) => ({ name, path: parts.slice(0, index + 1).join("/") })));
const filters = computed(() => [
  { value: "all" as const, label: "全部", count: scopeFiles.value.length },
  { value: "image" as const, label: "图片", count: scopeFiles.value.filter(entry => props.mediaKind(entry) === "image").length },
  { value: "video" as const, label: "视频", count: scopeFiles.value.filter(entry => props.mediaKind(entry) === "video").length },
  { value: "audio" as const, label: "音频", count: scopeFiles.value.filter(entry => props.mediaKind(entry) === "audio").length },
  { value: "other" as const, label: "其他", count: scopeFiles.value.filter(entry => !props.mediaKind(entry)).length },
]);
const displayEntries = computed(() => {
  const query = searchQuery.value.trim().toLocaleLowerCase();
  return scopeEntries.value.filter(entry => {
    if (query && !entry.name.toLocaleLowerCase().includes(query)) return false;
    if (selectedKind.value === "all") return true;
    return entry.type === "file" && (props.mediaKind(entry) ?? "other") === selectedKind.value;
  }).toSorted((left, right) => Number(right.type === "directory") - Number(left.type === "directory") || left.name.localeCompare(right.name, "zh-CN", { numeric: true }));
});

function selectDirectory(entry: DirectoryEntry) {
  navigateTo(entry.path);
}

function navigateTo(path: string) {
  if (navigationLocked.value) return;
  folder.value = path;
  selectedKind.value = "all";
}

function openEntry(entry: AssetEntry) {
  if (entry.type === "directory") navigateTo(entry.path);
  else if (props.mediaKind(entry)) emit("preview", entry);
}

function typeLabel(entry: AssetEntry) {
  if (entry.type === "directory") return "文件夹";
  const kind = props.mediaKind(entry);
  return kind === "image" ? "图片" : kind === "video" ? "视频" : kind === "audio" ? "音频" : entry.name.split(".").length > 1 ? entry.name.split(".").at(-1)?.toLocaleUpperCase() + " 文件" : "文件";
}

watch(() => props.newFolderParent, async parent => {
  if (parent === undefined) return;
  await nextTick();
  folderInput.value?.select();
}, { immediate: true });

watch(allEntries, () => {
  if (folder.value !== "." && !currentDirectory.value) folder.value = ".";
});
</script>

<style scoped lang="scss">
.assetBrowser {
  display: flex;
  flex: 1;
  width: 100%;
  height: 100%;
  min-width: 0;
  min-height: 0;
  color: var(--uiTextPrimary);

  .browserSidebar {
    display: flex;
    flex: 0 0 188px;
    flex-direction: column;
    gap: var(--uiSpace2);
    box-sizing: border-box;
    width: 188px;
    min-width: 0;
    padding: var(--uiSpace16) var(--uiSpace12);
    background: var(--uiFillSubtle);
    border-right: 1px solid var(--uiBorderSubtle);

    .sidebarTitle {
      padding: 0 var(--uiSpace12) var(--uiSpace12);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontTitle);
      font-weight: 600;
      line-height: var(--uiLineTitle);
      letter-spacing: -0.012em;
    }

    .allAssets {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      box-sizing: border-box;
      width: 100%;
      height: 34px;
      padding: 0 var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusFull);
      color: var(--uiTextSecondary);
      background: transparent;
      font: inherit;
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover:not(.active) {
        background: var(--uiFillSubtle);
        color: var(--uiTextPrimary);
      }

      &.active {
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
        font-weight: 600;
      }

      &:focus-visible {
        outline: none;
        background: var(--uiBrandTintStrong);
        color: var(--uiTextPrimary);
      }

      .assetCount {
        margin-left: auto;
        color: var(--uiTextTertiary);
        font-size: var(--uiFontLabel);
        font-weight: 400;
        font-variant-numeric: tabular-nums;
      }
    }

    .directoryHeading {
      display: flex;
      justify-content: space-between;
      margin: var(--uiSpace12) var(--uiSpace12) var(--uiSpace4);
      color: var(--uiTextTertiary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      font-variant-numeric: tabular-nums;
    }

    .directoryScroll {
      flex: 1;
      min-height: 0;

      .directoryTree {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace2);
        background: transparent;
        --el-tree-node-hover-bg-color: var(--uiFillSubtle);

        :deep(.el-tree-node__children) {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace2);
          margin-top: var(--uiSpace2);
        }

        :deep(.el-tree-node__content) {
          height: 34px;
          border-radius: var(--uiRadiusFull);
          color: var(--uiTextSecondary);
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

          &:hover {
            background: var(--uiFillSubtle);
            color: var(--uiTextPrimary);
          }
        }

        :deep(.el-tree-node:focus > .el-tree-node__content) {
          background: transparent;
        }

        :deep(.el-tree-node:focus-visible > .el-tree-node__content) {
          outline: none;
          background: var(--uiBrandTintStrong);
          color: var(--uiTextPrimary);
        }

        // D53：选中态只换中性底板与字重，严禁品牌红淡底或左侧竖条。
        :deep(.el-tree-node.is-current > .el-tree-node__content) {
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);
          font-weight: 600;
        }

        .directoryEntry {
          display: flex;
          flex: 1;
          align-items: center;
          gap: var(--uiSpace8);
          min-width: 0;
          padding-right: var(--uiSpace10);
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);

          svg { flex-shrink: 0; }
          span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
        }
      }
    }
  }

  .browserMain {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    background: var(--uiBgElevated);

    .browserHeader {
      padding: var(--uiSpace16) var(--uiSpace20) 0;

      .breadcrumb {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);
        min-height: 20px;
        padding-right: 36px;
        overflow-x: auto;
        color: var(--uiTextTertiary);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);

        svg { flex-shrink: 0; }

        button {
          flex-shrink: 0;
          max-width: 180px;
          overflow: hidden;
          padding: 2px var(--uiSpace4);
          border: 0;
          border-radius: var(--uiRadiusSm);
          color: var(--uiTextSecondary);
          background: transparent;
          font: inherit;
          text-overflow: ellipsis;
          white-space: nowrap;
          cursor: pointer;
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

          &:hover { color: var(--uiTextPrimary); background: var(--uiFillSubtle); }
          &[aria-current="page"] { color: var(--uiTextPrimary); font-weight: 500; }
          &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
        }
      }

      .headingRow {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace16);
        margin-top: var(--uiSpace8);

        .directoryTitle {
          min-width: 0;

          .titleLine {
            display: flex;
            align-items: center;
            gap: var(--uiSpace6);

            h2 {
              overflow: hidden;
              margin: 0;
              color: var(--uiTextPrimary);
              font-size: var(--uiFontTitle);
              font-weight: 600;
              line-height: var(--uiLineTitle);
              letter-spacing: -0.012em;
              text-overflow: ellipsis;
              white-space: nowrap;
            }

            .directoryMore { flex-shrink: 0; padding: var(--uiSpace6); }
          }

          p { margin: 4px 0 0; color: var(--uiTextSecondary); font-size: var(--uiFontLabel); line-height: var(--uiLineLabel); }
        }

        .headerActions {
          display: flex;
          flex-shrink: 0;
          align-items: center;
          gap: var(--uiSpace8);

          .searchInput { width: 200px; }
          .createButton { margin-left: 0; }
        }
      }

      .filterRow {
        display: flex;
        gap: var(--uiSpace4);
        overflow-x: auto;
        scrollbar-width: none;
        margin-top: var(--uiSpace12);
        padding-bottom: 0;

        &::-webkit-scrollbar { display: none; }

        .filterButton {
          display: inline-flex;
          flex-shrink: 0;
          align-items: center;
          gap: var(--uiSpace6);
          height: 30px;
          padding: 0 var(--uiSpace12);
          border: 0;
          border-radius: var(--uiRadiusFull);
          color: var(--uiTextSecondary);
          background: transparent;
          font: inherit;
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
          cursor: pointer;
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

          span { color: var(--uiTextTertiary); font-size: var(--uiFontLabel); font-variant-numeric: tabular-nums; }
          &:hover:not(.active) { color: var(--uiTextPrimary); background: var(--uiFillSubtle); }
          &.active { color: var(--uiTextPrimary); background: var(--uiFillDefault); font-weight: 600; }
          &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
        }
      }
    }

    .newFolderRow {
      display: flex;
      flex-shrink: 0;
      align-items: center;
      gap: var(--uiSpace8);
      margin: var(--uiSpace12) var(--uiSpace20) 0;
      padding: var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);

      > svg { flex-shrink: 0; color: var(--uiTextSecondary); }
      .folderNameInput { flex: 1; max-width: 320px; }
    }

    .assetScroll {
      flex: 1;
      min-height: 0;

      .assetGrid {
        display: grid;
        grid-template-columns: repeat(auto-fill, minmax(180px, 1fr));
        gap: var(--uiSpace12);
        padding: var(--uiSpace16) var(--uiSpace20) var(--uiSpace20);

        .assetCard {
          min-width: 0;
          overflow: hidden;
          border: 0;
          border-radius: var(--uiRadiusMd);
          background: var(--uiBgNode);
          box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);

          .assetOpen {
            display: block;
            width: 100%;
            padding: 0;
            border: 0;
            border-radius: inherit;
            color: inherit;
            background: transparent;
            font: inherit;
            text-align: left;
            cursor: default;
            transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

            &[type="button"] { cursor: pointer; }
            &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }

            .assetVisual {
              position: relative;
              display: flex;
              align-items: center;
              justify-content: center;
              aspect-ratio: 4 / 3;
              overflow: hidden;
              color: var(--uiTextTertiary);
              background: var(--uiFillSubtle);

              &.folderVisual, &.videoVisual, &.audioVisual { color: var(--uiTextSecondary); }

              .assetImage {
                width: 100%;
                height: 100%;

                .imageError { display: flex; align-items: center; justify-content: center; width: 100%; height: 100%; color: var(--uiTextTertiary); }
              }

              .assetVideo {
                position: absolute;
                inset: 0;
                width: 100%;
                height: 100%;
                border-radius: 0;

                .mediaBackdrop { opacity: 0.14; }
              }

              .playButton {
                position: absolute;
                display: flex;
                align-items: center;
                justify-content: center;
                width: 40px;
                height: 40px;
                border: 0;
                border-radius: var(--uiRadiusFull);
                background: var(--uiMaterialGlass);
                box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);

                svg { margin-left: 2px; }
              }

              .mediaBadge {
                position: absolute;
                bottom: var(--uiSpace8);
                left: var(--uiSpace8);
                padding: 2px var(--uiSpace8);
                border-radius: var(--uiRadiusFull);
                color: var(--uiTextPrimary);
                background: color-mix(in oklch, var(--uiBgElevated) 90%, transparent);
                font-size: var(--uiFontCaption);
                line-height: var(--uiLineCaption);
              }
            }

            .assetName {
              display: block;
              overflow: hidden;
              padding: var(--uiSpace12) var(--uiSpace12) 0;
              font-size: var(--uiFontBodySm);
              font-weight: 500;
              line-height: var(--uiLineBodySm);
              text-overflow: ellipsis;
              white-space: nowrap;
            }
          }

          .cardFooter {
            display: flex;
            align-items: center;
            justify-content: space-between;
            gap: var(--uiSpace6);
            padding: 2px var(--uiSpace6) var(--uiSpace8) var(--uiSpace12);

            .assetDetails { min-width: 0; overflow: hidden; color: var(--uiTextSecondary); font-size: var(--uiFontLabel); text-overflow: ellipsis; white-space: nowrap; }
            .moreButton { flex-shrink: 0; width: 28px; height: 28px; padding: 0; color: var(--uiTextSecondary); }
          }
        }
      }

      .emptyState {
        display: flex;
        flex-direction: column;
        align-items: center;
        justify-content: center;
        gap: var(--uiSpace12);
        min-height: 240px;
        padding: var(--uiSpace40) var(--uiSpace20);
        color: var(--uiTextTertiary);
        font-size: var(--uiFontBodySm);
      }
    }
  }
}

@media (max-width: 820px) {
  .assetBrowser {
    .browserMain {
      .browserHeader {
        .headingRow {
          align-items: stretch;
          flex-direction: column;
          gap: var(--uiSpace10);

          .headerActions {
            width: 100%;

            .searchInput { flex: 1; width: auto; }
          }
        }
      }
    }
  }
}

@media (max-width: 640px) {
  .assetBrowser {
    flex-direction: column;

    .browserSidebar {
      flex: 0 0 auto;
      width: 100%;
      padding: var(--uiSpace12) var(--uiSpace16) 0;
      border-right: 0;
      background: transparent;

      .sidebarTitle { padding: 0 0 var(--uiSpace8); }
      .directoryHeading { margin: var(--uiSpace8) var(--uiSpace4) var(--uiSpace4); }
      .directoryScroll { flex: 0 1 auto; max-height: 112px; }
    }

    .browserMain {
      .browserHeader {
        padding: var(--uiSpace12) var(--uiSpace16) 0;

        .breadcrumb { padding-right: 0; }
      }

      .newFolderRow {
        gap: var(--uiSpace6);
        margin-right: var(--uiSpace16);
        margin-left: var(--uiSpace16);
        padding: var(--uiSpace8);

        > svg { display: none; }
      }

      .assetScroll .assetGrid {
        grid-template-columns: repeat(2, minmax(0, 1fr));
        gap: var(--uiSpace12);
        padding: var(--uiSpace16);
      }
    }
  }
}
</style>
