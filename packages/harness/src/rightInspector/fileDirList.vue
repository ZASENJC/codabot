<template>
  <div class="dirPane" :class="{ inPopover }">
    <div class="dirToolbar">
      <div class="breadcrumbs" role="navigation" aria-label="当前目录路径">
        <button
          type="button"
          class="crumbBtn"
          :class="{ current: !currentDirPath }"
          title="工程根目录"
          @click="emit('navigateDir', '')">
          <icon-home :size="13" aria-hidden="true" />
          <span>根目录</span>
        </button>
        <template v-for="crumb in breadcrumbs" :key="crumb.path">
          <span class="crumbSep" aria-hidden="true">/</span>
          <button
            type="button"
            class="crumbBtn"
            :class="{ current: crumb.path === currentDirPath }"
            :title="crumb.path"
            @click="emit('navigateDir', crumb.path)">
            {{ crumb.name }}
          </button>
        </template>
      </div>
      <div class="dirActions">
        <button
          v-if="currentDirPath"
          type="button"
          class="toolIconBtn"
          aria-label="返回上一级目录"
          title="返回上一级"
          @click="emit('navigateUp')">
          <icon-arrow-up :size="14" aria-hidden="true" />
        </button>
        <button
          v-if="!isGuidePreview"
          type="button"
          class="toolIconBtn"
          aria-label="新建文件"
          title="新建文件"
          @click="emit('createItem', 'file')">
          <icon-file-plus :size="14" aria-hidden="true" />
        </button>
        <button
          v-if="!isGuidePreview"
          type="button"
          class="toolIconBtn"
          aria-label="新建文件夹"
          title="新建文件夹"
          @click="emit('createItem', 'directory')">
          <icon-folder-plus :size="14" aria-hidden="true" />
        </button>
        <button
          type="button"
          class="toolIconBtn"
          :disabled="loadingDir"
          aria-label="刷新当前目录"
          title="刷新目录"
          @click="emit('refresh')">
          <icon-refresh :size="14" :class="{ spin: loadingDir }" aria-hidden="true" />
        </button>
        <button
          v-if="collapsible"
          type="button"
          class="toolIconBtn active"
          aria-pressed="true"
          aria-label="收起右侧文件目录"
          title="收起目录"
          @click="emit('collapse')">
          <icon-list :size="15" class="dirToggleIcon" aria-hidden="true" />
        </button>
      </div>
    </div>

    <div class="dirFilterRow">
      <textInput
        ref="filterInputRef"
        :modelValue="dirFilter"
        size="small"
        clearable
        placeholder="筛选当前目录或输入相对路径回车打开…"
        aria-label="筛选目录或输入路径打开"
        @update:modelValue="emit('update:dirFilter', $event)"
        @keydown.enter.prevent="emit('openFromFilter')" />
    </div>

    <p v-if="dirError" class="dirAlert" role="alert">{{ dirError }}</p>

    <div class="dirListScroll" :aria-busy="loadingDir">
      <p v-if="!loadingDir && !entries.length" class="dirEmpty">
        {{ dirFilter.trim() ? "当前目录无匹配项，按 Enter 可尝试按相对路径直接打开。" : "此目录为空。" }}
      </p>
      <ul v-else class="entryList">
        <li
          v-for="entry in entries"
          :key="entry.path"
          class="entryRow"
          :class="{ active: activeTabPath === entry.path, hiddenItem: entry.name.startsWith('.') }">
          <button
            type="button"
            class="entryMain"
            :title="entry.path"
            @click="emit('selectEntry', entry)">
            <icon-folder v-if="entry.type === 'directory'" :size="15" class="entryIcon folder" aria-hidden="true" />
            <icon-photo v-else-if="isMediaPath(entry.path)" :size="15" class="entryIcon media" aria-hidden="true" />
            <icon-file-code v-else :size="15" class="entryIcon" aria-hidden="true" />
            <span class="entryName">{{ entry.name }}</span>
            <icon-chevron-right v-if="entry.type === 'directory'" :size="13" class="entryChevron" aria-hidden="true" />
          </button>
          <div v-if="!isGuidePreview" class="entryActions">
            <button
              type="button"
              class="entryActionBtn"
              :aria-label="`在文件管理器中定位 ${entry.name}`"
              title="在文件管理器中定位"
              @click.stop="emit('revealEntry', entry.path)">
              <icon-folder-share :size="13" aria-hidden="true" />
            </button>
          </div>
        </li>
      </ul>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import {
  IconArrowUp,
  IconChevronRight,
  IconFileCode,
  IconFilePlus,
  IconFolder,
  IconFolderPlus,
  IconFolderShare,
  IconHome,
  IconList,
  IconPhoto,
  IconRefresh,
} from "@tabler/icons-vue";
import { mediaKindForPath } from "../format";
import { useHost, type HarnessWorkspaceEntry } from "../host";

const {
  isMediaFile,
  components: { textInput },
} = useHost();

const props = defineProps<{
  currentDirPath: string;
  entries: readonly HarnessWorkspaceEntry[];
  activeTabPath: string | null;
  loadingDir?: boolean;
  dirError?: string;
  dirFilter: string;
  isGuidePreview?: boolean;
  inPopover?: boolean;
  collapsible?: boolean;
}>();

const emit = defineEmits<{
  "update:dirFilter": [value: string];
  navigateDir: [path: string];
  navigateUp: [];
  refresh: [];
  createItem: [kind: "file" | "directory"];
  selectEntry: [entry: HarnessWorkspaceEntry];
  openFromFilter: [];
  revealEntry: [path: string];
  collapse: [];
}>();

const filterInputRef = ref<{ focus?: () => void }>();

const breadcrumbs = computed(() => {
  if (!props.currentDirPath) return [];
  const parts = props.currentDirPath.split("/").filter(Boolean);
  return parts.map((name, idx) => ({
    name,
    path: parts.slice(0, idx + 1).join("/"),
  }));
});

function isMediaPath(path: string): boolean {
  return isMediaFile(path) || mediaKindForPath(path) !== null;
}

defineExpose({
  focusFilter: () => filterInputRef.value?.focus?.(),
});
</script>

<style scoped lang="scss">
.dirPane {
  display: flex;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
  height: 100%;
  overflow: hidden;

  &.inPopover {
    height: auto;
    max-height: min(64vh, 440px);
  }

  .dirToolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace6);
    flex-shrink: 0;
    padding: var(--uiSpace8) var(--uiSpace10) var(--uiSpace6);

    .breadcrumbs {
      display: flex;
      flex: 1;
      align-items: center;
      gap: 2px;
      min-width: 0;
      overflow-x: auto;
      scrollbar-width: none;

      &::-webkit-scrollbar { display: none; }

      .crumbBtn {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        flex-shrink: 0;
        height: 24px;
        padding: 0 var(--uiSpace6);
        border: 0;
        border-radius: var(--uiRadiusSm);
        background: transparent;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-weight: 500;
        cursor: pointer;

        &:hover { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
        &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
        &.current { color: var(--uiTextPrimary); font-weight: 600; }
      }

      .crumbSep {
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
      }
    }

    .dirActions {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace2);
      flex-shrink: 0;
    }
  }

  .dirFilterRow {
    flex-shrink: 0;
    padding: 0 var(--uiSpace10) var(--uiSpace8);
  }

  .dirAlert {
    margin: 0 var(--uiSpace10) var(--uiSpace8);
    padding: var(--uiSpace6) var(--uiSpace10);
    border-radius: var(--uiRadiusSm);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontCaption);
  }

  .dirListScroll {
    flex: 1;
    min-height: 0;
    padding: 0 var(--uiSpace8) var(--uiSpace10);
    overflow-y: auto;
    overscroll-behavior: contain;

    .dirEmpty {
      margin: 0;
      padding: var(--uiSpace12) var(--uiSpace10);
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillSubtle);
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
    }

    .entryList {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
      margin: 0;
      padding: 0;
      list-style: none;

      .entryRow {
        display: flex;
        align-items: center;
        gap: var(--uiSpace4);
        border-radius: var(--uiRadiusSm);
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover {
          background: var(--uiFillSubtle);

          .entryActions { opacity: 1; }
        }

        &:focus-within {
          .entryActions { opacity: 1; }
        }

        &.active {
          background: var(--uiFillDefault);

          .entryName { font-weight: 600; color: var(--uiTextPrimary); }
        }

        &.hiddenItem .entryName {
          color: var(--uiTextSecondary);
        }

        .entryMain {
          display: flex;
          flex: 1;
          align-items: center;
          gap: var(--uiSpace8);
          min-width: 0;
          height: 30px;
          padding: 0 var(--uiSpace8);
          border: 0;
          border-radius: inherit;
          background: transparent;
          color: var(--uiTextPrimary);
          font-size: var(--uiFontLabel);
          text-align: left;
          cursor: pointer;

          &:focus-visible { outline: none; background: var(--uiFillStrong); }

          .entryIcon {
            flex-shrink: 0;
            color: var(--uiTextTertiary);

            &.folder { color: var(--uiTextSecondary); }
            &.media { color: var(--uiInfoIcon); }
          }

          .entryName {
            flex: 1;
            min-width: 0;
            overflow: hidden;
            text-overflow: ellipsis;
            white-space: nowrap;
          }

          .entryChevron {
            flex-shrink: 0;
            color: var(--uiTextTertiary);
          }
        }

        .entryActions {
          display: inline-flex;
          align-items: center;
          padding-right: var(--uiSpace4);
          opacity: 0;
          transition: opacity var(--uiDurationFast) var(--uiEaseStandard);

          @media (pointer: coarse) { opacity: 1; }

          .entryActionBtn {
            display: grid;
            place-items: center;
            width: 22px;
            height: 22px;
            padding: 0;
            border: 0;
            border-radius: var(--uiRadiusFull);
            background: transparent;
            color: var(--uiTextTertiary);
            cursor: pointer;

            &:hover { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
            &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
          }
        }
      }
    }
  }

  .toolIconBtn {
    display: grid;
    place-items: center;
    flex-shrink: 0;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;

    &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
    &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
    &:disabled { opacity: 0.4; cursor: not-allowed; }
    &.active { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
  }

  .dirToggleIcon { transform: scaleX(-1); }

  .spin { animation: harnessDirSpin 0.9s linear infinite; }
}

@keyframes harnessDirSpin {
  to { transform: rotate(360deg); }
}

@media (prefers-reduced-motion: reduce) {
  .dirPane .spin { animation: none; }
}
</style>
