<template>
  <actionButton v-if="!hideTrigger" class="workspaceButton" size="medium" compactTouch :loading="selecting" :disabled="loading || disabled" :title="selectedDirectory || '选择工作目录'" aria-label="选择工作目录" @click="chooseDirectory">
    <icon-folder v-if="!selecting" :size="16" aria-hidden="true" />
    <span class="directoryName">{{ selectedDirectory ? selectedDirectory.split(/[\\/]/).filter(Boolean).at(-1) || selectedDirectory : '工作目录' }}</span>
    <component :is="dialogVisible ? IconChevronUp : IconChevronDown" :size="14" aria-hidden="true" />
  </actionButton>
  <modalDialog v-model="dialogVisible" :title="isMobile && !isRemoteMobile ? '选择手机工作目录' : '选择服务器工作目录'" width="520px" alignCenter :closeOnClickModal="!editing" :closeOnPressEscape="!editing" :showClose="!editing" @close="finishSelection?.(null)">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge"><icon-folder aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">{{ isMobile && !isRemoteMobile ? "选择手机工作目录" : "选择服务器工作目录" }}</span>
    </template>
    <div class="workspaceBrowser">
      <div class="directoryHeader">
        <actionButton iconOnly variant="secondary" size="medium" compactTouch :disabled="loading || editing || !listing?.path" aria-label="上一级目录" @click="loadDirectory(listing?.parent ?? '')">
          <icon-arrow-left :size="16" aria-hidden="true" />
        </actionButton>
        <span class="directoryPath" :title="listing?.absolutePath">{{ isMobile && !isRemoteMobile ? '手机工作区' : '服务器工作区' }}{{ listing?.path ? ` / ${listing.path}` : '' }}</span>
        <actionButton variant="secondary" size="medium" compactTouch :disabled="loading || editing || !listing || !!browseError" @click="manageEntry('mkdir')">
          <icon-folder-plus :size="16" aria-hidden="true" />
          <span>新建文件夹</span>
        </actionButton>
      </div>
      <inlineAlert v-if="browseError" :title="browseError" type="error" />
      <div class="entryTableShell" :aria-busy="loading">
        <loadingMask :loading="loading" />
        <div class="entryTableWrap">
          <table class="entryTable">
            <thead>
              <tr>
                <th scope="col" class="nameCol">名称</th>
                <th scope="col" class="actionsCol">操作</th>
              </tr>
            </thead>
            <tbody v-if="listing?.entries.length">
              <tr v-for="row in listing.entries" :key="`${row.type}:${row.path}`" class="entryRow">
                <td class="nameCell">
                  <actionButton v-if="row.type === 'directory'" class="entryName" compactTouch :title="row.name" :disabled="loading || editing" @click="loadDirectory([listing?.path, row.path].filter(Boolean).join('/'))">
                    <icon-folder :size="18" aria-hidden="true" />
                    <span>{{ row.name }}</span>
                  </actionButton>
                  <span v-else class="fileName" :title="row.name"><icon-file :size="18" aria-hidden="true" /><span>{{ row.name }}</span></span>
                </td>
                <td class="actionsCell">
                  <div class="rowActions">
                    <actionButton class="rowAction" compactTouch :disabled="loading || editing" :aria-label="`重命名 ${row.name}`" @click="manageEntry('rename', row)">重命名</actionButton>
                    <actionButton class="rowAction dangerAction" compactTouch :disabled="loading || editing" :aria-label="`删除 ${row.name}`" @click="manageEntry('remove', row)">删除</actionButton>
                  </div>
                </td>
              </tr>
            </tbody>
            <tbody v-else>
              <tr class="emptyRow">
                <td colspan="2" class="emptyCell">当前目录为空</td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </div>
    <template #footer>
      <actionButton variant="secondary" size="medium" compactTouch :disabled="editing" @click="dialogVisible = false">取消</actionButton>
      <actionButton variant="primary" size="medium" compactTouch :disabled="loading || editing || !listing || !!browseError" @click="confirmDirectory">选择此目录</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import axios from "axios";
import { onBeforeUnmount, ref } from "vue";
import { IconFolder, IconFolderPlus, IconFile, IconChevronDown, IconChevronUp, IconArrowLeft } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import loadingMask from "@/components/ui/loadingMask.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import { toast } from "@/components/ui/toast";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import { isMobile, isDesktop, isRemoteMobile, isRemoteConnection } from "@/lib/platform";
import { isWeb } from "@/lib/host";
import { pickLocalDirectory } from "@/lib/localDirectory";

type WorkspaceEntry = { name: string; path: string; type: "file" | "directory" };
type DirectoryListing = {
  path: string;
  absolutePath: string;
  parent: string | null;
  entries: WorkspaceEntry[];
};

const selectedDirectory = defineModel<string>({ default: "" });
const props = defineProps<{ disabled?: boolean; hideTrigger?: boolean }>();
const dialogVisible = ref(false);
const selecting = ref(false);
const loading = ref(false);
const editing = ref(false);
const listing = ref<DirectoryListing>();
const browseError = ref("");
let finishSelection: ((directory: string | null) => void) | undefined;
onBeforeUnmount(() => finishSelection?.(null));
defineExpose({ chooseDirectory, selecting });

async function chooseDirectory(): Promise<string | null> {
  if (selecting.value || loading.value || props.disabled) return null;
  selecting.value = true;
  try {
    if (isWeb) {
      const directory = await pickLocalDirectory();
      if (directory) selectedDirectory.value = directory;
      return directory;
    }
    if (isDesktop && !isRemoteConnection) {
      const { data } = await axios.post<{ data: { directory: string | null } }>("/api/desktop/selectDirectory", null, { headers: { "x-coda-desktop": "1" } });
      if (data.data.directory) selectedDirectory.value = data.data.directory;
      return data.data.directory;
    }
    const { data } = await axios.post<{ code: number; data: { native: boolean; directory: string | null } }>("/api/workspaces/selectDirectory", null, { headers: { "x-coda-workspace": "1" } });
    if (data.data.native) {
      if (data.data.directory) selectedDirectory.value = data.data.directory;
      return data.data.directory;
    } else {
      dialogVisible.value = true;
      void loadDirectory("");
      return await new Promise<string | null>(resolve => { finishSelection = resolve; });
    }
  } catch (error) {
    toast.error(axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message || "无法打开文件夹选择器，请重试" : error instanceof Error ? error.message : "无法打开文件夹选择器，请重试");
    return null;
  }
  finally { selecting.value = false; finishSelection = undefined; }
}

async function loadDirectory(path: string) {
  if (loading.value) return;
  loading.value = true;
  browseError.value = "";
  try {
    const { data } = await axios.get<{ code: number; data: Omit<DirectoryListing, "entries">; message: string }>("/api/workspaces/list", { params: { path }, headers: { "x-coda-workspace": "1" } });
    if (data.code !== 200) throw new Error(data.message);
    listing.value = { ...data.data, entries: [] };
    const { entries } = await useWorkspaceFiles(data.data.absolutePath).list();
    listing.value = { ...data.data, entries: entries.sort((a, b) => Number(b.type === "directory") - Number(a.type === "directory") || a.name.localeCompare(b.name, "zh-CN", { numeric: true })) };
  } catch (err) {
    browseError.value = axios.isAxiosError<{ message?: string }>(err) ? err.response?.data?.message || "读取目录失败，请重试" : "读取目录失败，请重试";
  } finally { loading.value = false; }
}

async function manageEntry(action: "mkdir" | "rename" | "remove", entry?: WorkspaceEntry) {
  const directory = listing.value;
  if (!directory || loading.value || editing.value || browseError.value || (action !== "mkdir" && !entry)) return;
  const files = useWorkspaceFiles(directory.absolutePath);
  editing.value = true;
  try {
    if (action === "remove" && entry) {
      await confirmDialog.confirm(entry.type === "directory"
        ? `确定删除文件夹“${entry.name}”及其全部内容？此操作无法撤销。`
        : `确定删除文件“${entry.name}”？此操作无法撤销。`, "删除确认", {
        type: "warning", confirmButtonText: "删除", cancelButtonText: "取消",
      });
      await files.remove(entry.path, entry.type === "directory");
    } else {
      const { value } = await confirmDialog.prompt("请输入名称", action === "mkdir" ? "新建文件夹" : "重命名", {
        inputValue: entry?.name ?? "新建文件夹",
        inputValidator: value => {
          const name = value?.trim();
          return !!name && name !== "." && name !== ".." && !/[\\/:*?"<>|\u0000-\u001f]/.test(name) || "请输入有效的单个文件或文件夹名称";
        },
        confirmButtonText: action === "mkdir" ? "创建" : "保存", cancelButtonText: "取消",
      });
      const name = value.trim();
      if (action === "mkdir") await files.mkdir(name);
      else if (entry && name !== entry.name) await files.rename(entry.path, name);
      else return;
    }
    if (entry?.type === "directory") {
      const path = `${directory.absolutePath.replaceAll("\\", "/").replace(/\/$/, "")}/${entry.path}`;
      const selected = selectedDirectory.value.replaceAll("\\", "/").replace(/\/$/, "");
      if (selected === path || selected.startsWith(`${path}/`)) selectedDirectory.value = "";
    }
    await loadDirectory(directory.path);
  } catch (error) {
    if (error !== "cancel" && error !== "close") toast.error(axios.isAxiosError<{ message?: string }>(error)
      ? error.response?.data?.message || "操作失败，请重试" : error instanceof Error ? error.message : "操作失败，请重试");
  } finally { editing.value = false; }
}

function confirmDirectory() {
  if (loading.value || editing.value || !listing.value || browseError.value) return;
  selectedDirectory.value = listing.value.absolutePath;
  finishSelection?.(listing.value.absolutePath);
  dialogVisible.value = false;
}
</script>

<style lang="scss" scoped>
.workspaceButton {
  max-width: min(340px, 100%);

  .directoryName { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  svg { flex-shrink: 0; }
}

.workspaceBrowser {
  display: flex;
  flex-direction: column;
  gap: 12px;

  .directoryHeader {
    display: flex;
    align-items: center;
    gap: 12px;

    .directoryPath {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBody);
      line-height: var(--uiLineBody);
    }
  }

  .entryTableShell {
    position: relative;
    overflow: hidden;
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgSurface);

    .entryTableWrap {
      height: 300px;
      overflow-y: auto;
      overflow-x: hidden;

      .entryTable {
        width: 100%;
        table-layout: fixed;
        border-collapse: separate;
        border-spacing: 0;

        thead {
          th {
            position: sticky;
            top: 0;
            z-index: 1;
            padding: var(--uiSpace8) var(--uiSpace12);
            background: var(--uiBgSurface);
            border-bottom: 1px solid var(--uiBorderSubtle);
            color: var(--uiTextSecondary);
            font-size: var(--uiFontLabel);
            line-height: var(--uiLineLabel);
            font-weight: 500;
            text-align: left;
            white-space: nowrap;
          }

          .nameCol {
            min-width: 160px;
          }

          .actionsCol {
            width: 136px;
            text-align: right;
          }
        }

        tbody {
          .entryRow {
            transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

            &:hover {
              background: var(--uiFillSubtle);
            }

            td {
              padding: var(--uiSpace6) var(--uiSpace12);
              border-bottom: 1px solid var(--uiBorderSubtle);
              color: var(--uiTextPrimary);
              font-size: var(--uiFontBodySm);
              line-height: var(--uiLineBodySm);
              vertical-align: middle;
            }

            &:last-child td {
              border-bottom: none;
            }

            .nameCell {
              min-width: 0;
              overflow: hidden;
            }

            .actionsCell {
              text-align: right;
              white-space: nowrap;
            }
          }

          .emptyRow .emptyCell {
            height: 240px;
            padding: var(--uiSpace24) var(--uiSpace16);
            color: var(--uiTextTertiary);
            font-size: var(--uiFontBodySm);
            line-height: var(--uiLineBodySm);
            text-align: center;
            vertical-align: middle;
          }
        }
      }

      @media (max-width: 640px), (pointer: coarse) {
        .entryTable {
          thead .actionsCol {
            width: 152px;
          }

          tbody .entryRow td {
            padding: var(--uiSpace4) var(--uiSpace8);
          }
        }

        .entryName.actionButton,
        .rowActions .rowAction.actionButton {
          min-height: 44px;
        }
      }
    }
  }

  .entryName.actionButton {
    gap: var(--uiSpace6);
    max-width: 100%;
    padding: 0 var(--uiSpace4);
    color: var(--uiTextPrimary);

    svg { flex-shrink: 0; color: var(--uiTextSecondary); }
    span { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  }

  .rowActions {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);

    .rowAction.actionButton { padding: 0 var(--uiSpace6); }
    .dangerAction.actionButton {
      color: var(--uiDangerText);
      &:hover:not(:disabled), &:focus-visible { background: var(--uiDangerTint); color: var(--uiDangerText); }
      &:active:not(:disabled) { background: var(--uiDangerTintHover); color: var(--uiDangerText); }
    }

    @media (max-width: 640px), (pointer: coarse) {
      gap: var(--uiSpace8);
    }
  }

  .fileName {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    min-width: 0;
    svg { flex-shrink: 0; color: var(--uiTextSecondary); }
    span { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  }
}
</style>
